//! Session audio timeline, replay buffer and de-duplication across reconnects (STT-29, STT-30).
//!
//! Every frame received from capture gets a position on the run's audio timeline (20 ms each).
//! Deepgram's times are relative to the first audio sent on a socket, so each socket records the
//! timeline position of its first byte (`origin`). While disconnected, the last 10 s of audio is
//! held; on reconnect it is sent first, and anything recognised from it is `replayed`.

use std::collections::VecDeque;

use rhema_audio::{FRAME_MS, Frame};

/// Words ending within this much of the last final's end count as already emitted.
const DEDUP_SLACK_MS: u64 = 10;

/// Timeline bookkeeping for one run.
#[derive(Debug, Clone)]
pub struct Timeline {
    replay_frames: usize,
    next_ms: u64,
    /// Recently sent frames on the current socket (bounded to the replay window).
    sent: VecDeque<(u64, Frame)>,
    /// Frames held while disconnected.
    pending: VecDeque<(u64, Frame)>,
    origin_ms: u64,
    /// Audio before this point on the current socket is replay.
    replay_until_ms: u64,
    last_final_end_ms: u64,
    reconnected: bool,
}

impl Timeline {
    /// `replay_ms`: how much audio to hold while disconnected (10 s).
    pub fn new(replay_ms: u64) -> Self {
        Self {
            replay_frames: (replay_ms / u64::from(FRAME_MS)).max(1) as usize,
            next_ms: 0,
            sent: VecDeque::new(),
            pending: VecDeque::new(),
            origin_ms: 0,
            replay_until_ms: 0,
            last_final_end_ms: 0,
            reconnected: false,
        }
    }

    /// Assigns the next timeline position to a frame from capture.
    pub fn stamp(&mut self) -> u64 {
        let ms = self.next_ms;
        self.next_ms += u64::from(FRAME_MS);
        ms
    }

    /// Records a frame sent on the current socket.
    pub fn sent(&mut self, ms: u64, frame: Frame) {
        self.sent.push_back((ms, frame));
        while self.sent.len() > self.replay_frames {
            self.sent.pop_front();
        }
    }

    /// Holds a frame while disconnected; only the newest `replay` window is kept.
    pub fn hold(&mut self, ms: u64, frame: Frame) {
        self.pending.push_back((ms, frame));
        while self.pending.len() > self.replay_frames {
            self.pending.pop_front();
        }
    }

    /// The socket dropped. Audio sent after the last final (it may never have been
    /// transcribed) is moved into the replay buffer ahead of what arrives while disconnected.
    pub fn disconnected(&mut self) {
        let unconfirmed: Vec<(u64, Frame)> = self
            .sent
            .drain(..)
            .filter(|(ms, _)| ms + u64::from(FRAME_MS) > self.last_final_end_ms)
            .collect();
        for item in unconfirmed.into_iter().rev() {
            self.pending.push_front(item);
        }
        while self.pending.len() > self.replay_frames {
            self.pending.pop_front();
        }
    }

    /// A socket opened. Returns the frames to send before live audio. `first` is false for the
    /// run's first socket (nothing is replayed then).
    pub fn connected(&mut self, first: bool) -> Vec<(u64, Frame)> {
        self.sent.clear();
        let replay: Vec<(u64, Frame)> = self.pending.drain(..).collect();
        self.reconnected = !first;
        self.origin_ms = replay.first().map_or(self.next_ms, |(ms, _)| *ms);
        self.replay_until_ms = if first { self.origin_ms } else { self.next_ms };
        replay
    }

    /// Deepgram socket seconds → session timeline ms.
    pub fn to_ms(&self, socket_secs: f64) -> u64 {
        self.origin_ms + (socket_secs.max(0.0) * 1000.0).round() as u64
    }

    /// Whether text starting at `start_ms` came (at least partly) from replayed audio.
    pub fn is_replayed(&self, start_ms: u64) -> bool {
        self.reconnected && start_ms < self.replay_until_ms
    }

    pub fn last_final_end_ms(&self) -> u64 {
        self.last_final_end_ms
    }

    /// Whether a word ending at `end_ms` was already emitted in an earlier final. Only applies
    /// on a reconnected socket, where replay may re-transcribe audio already finalised.
    pub fn already_final(&self, end_ms: u64) -> bool {
        self.reconnected && end_ms <= self.last_final_end_ms + DEDUP_SLACK_MS
    }

    pub fn final_emitted(&mut self, end_ms: u64) {
        self.last_final_end_ms = self.last_final_end_ms.max(end_ms);
    }

    /// Puts frames that were taken for replay but never sent back in front of the held audio.
    pub fn requeue(&mut self, frames: &[(u64, Frame)]) {
        for item in frames.iter().rev() {
            self.pending.push_front(*item);
        }
        while self.pending.len() > self.replay_frames {
            self.pending.pop_front();
        }
    }

    /// Frames currently held for replay.
    pub fn held(&self) -> usize {
        self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(t: &mut Timeline, n: usize, connected: bool) {
        for _ in 0..n {
            let ms = t.stamp();
            if connected {
                t.sent(ms, Frame::silent(0));
            } else {
                t.hold(ms, Frame::silent(0));
            }
        }
    }

    #[test]
    fn first_socket_has_no_replay() {
        let mut t = Timeline::new(10_000);
        assert!(t.connected(true).is_empty());
        feed(&mut t, 50, true);
        assert_eq!(t.to_ms(0.5), 500);
        assert!(!t.is_replayed(0));
        assert!(!t.already_final(0));
    }

    #[test]
    fn replay_holds_last_10s_and_maps_times() {
        let mut t = Timeline::new(10_000);
        t.connected(true);
        feed(&mut t, 100, true); // 2 s sent
        t.final_emitted(1_500); // finals up to 1.5 s
        t.disconnected();
        feed(&mut t, 750, false); // 15 s offline
        assert_eq!(t.held(), 500, "capped at 10 s");
        let replay = t.connected(false);
        assert_eq!(replay.len(), 500);
        // Oldest held audio is 7 s into the outage window: 2 s + 15 s − 10 s = 7 s.
        assert_eq!(replay[0].0, 7_000);
        assert_eq!(t.to_ms(0.0), 7_000);
        assert!(t.is_replayed(t.to_ms(3.0)));
        assert!(!t.is_replayed(17_000), "live audio after the replay");
    }

    #[test]
    fn unconfirmed_sent_audio_is_replayed() {
        let mut t = Timeline::new(10_000);
        t.connected(true);
        feed(&mut t, 100, true); // 0..2000 ms sent
        t.final_emitted(1_200);
        t.disconnected();
        feed(&mut t, 10, false); // 2000..2200 ms offline
        let replay = t.connected(false);
        assert_eq!(replay.first().map(|r| r.0), Some(1_200));
        assert_eq!(replay.len(), 50);
        assert!(t.already_final(1_200));
        assert!(t.already_final(1_205));
        assert!(!t.already_final(1_260));
    }
}
