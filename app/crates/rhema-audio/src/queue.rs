//! Bounded frame channel that drops the **oldest** frame when full and counts every drop
//! (STT-16).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Frame;

/// Totals for a frame channel.
#[derive(Debug, Default)]
pub struct QueueStats {
    sent: AtomicU64,
    dropped: AtomicU64,
}

impl QueueStats {
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Sending half. Holds a receiver clone so it can evict the oldest frame itself.
#[derive(Debug, Clone)]
pub struct FrameSender {
    tx: flume::Sender<Frame>,
    evict: flume::Receiver<Frame>,
    stats: Arc<QueueStats>,
}

/// Creates a channel holding at most `capacity` frames (minimum 1).
pub fn frame_channel(capacity: usize) -> (FrameSender, flume::Receiver<Frame>) {
    let (tx, rx) = flume::bounded(capacity.max(1));
    (
        FrameSender {
            tx,
            evict: rx.clone(),
            stats: Arc::default(),
        },
        rx,
    )
}

impl FrameSender {
    /// Sends without blocking. When full, the oldest queued frame is dropped and counted.
    pub fn send(&self, frame: Frame) {
        self.stats.sent.fetch_add(1, Ordering::Relaxed);
        let mut frame = frame;
        loop {
            match self.tx.try_send(frame) {
                Ok(()) => return,
                Err(flume::TrySendError::Full(f)) => {
                    if self.evict.try_recv().is_ok() {
                        self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    frame = f;
                }
                Err(flume::TrySendError::Disconnected(_)) => return,
            }
        }
    }

    pub fn stats(&self) -> Arc<QueueStats> {
        self.stats.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME_SAMPLES;

    fn f(seq: u64) -> Frame {
        Frame {
            seq,
            samples: [0; FRAME_SAMPLES],
            digital_silence: true,
        }
    }

    #[test]
    fn drops_oldest_and_counts() {
        let (tx, rx) = frame_channel(3);
        for i in 0..5 {
            tx.send(f(i));
        }
        let got: Vec<u64> = rx.try_iter().map(|x| x.seq).collect();
        assert_eq!(got, vec![2, 3, 4]);
        assert_eq!(tx.stats().dropped(), 2);
        assert_eq!(tx.stats().sent(), 5);
    }
}
