//! What the desk shows about listening that `Core` does not hold: the listening bar, meter, provider
//! and the marked phrases in the transcript. Written only by the listening service and by
//! [`Listening::asked`]. The transcript itself and both detection lists are read from `Core::feeds`.

use std::collections::BTreeMap;

use rhema_core::{Millis, Passage, RunId};
use rune::Live;

/// Listening bar state (UI-37).
#[derive(Clone, Debug, PartialEq)]
pub enum Bar {
    /// Never started this session.
    Idle,
    Connecting,
    Listening {
        since: Millis,
    },
    Reconnecting {
        since: Millis,
    },
    /// Not transcribing, with the reason shown inline.
    Error(String),
    /// Stopped after a session that ran `ms`.
    Stopped {
        ms: u64,
    },
}

impl Bar {
    pub fn is_running(&self) -> bool {
        matches!(self, Bar::Connecting | Bar::Listening { .. } | Bar::Reconnecting { .. })
    }

    /// When transcription first worked, while it is running.
    pub fn since(&self) -> Option<Millis> {
        match self {
            Bar::Listening { since } | Bar::Reconnecting { since } => Some(*since),
            _ => None,
        }
    }
}

/// What the microphone is giving us while listening.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mic {
    #[default]
    Good,
    Quiet,
    /// Exact silence: usually a refused permission.
    Silent,
    /// It stopped working and another one is being looked for.
    Lost,
}

/// Which problem a line above the listening bar is about; at most one line for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Note {
    Connection,
    Mic,
    Behind,
    /// Listening on a different mic from the chosen one.
    Switched,
}

/// The tallest a meter bar gets, in points.
pub const METER_H: f32 = 14.0;

/// The six-bar level meter. Bar heights are live values, written from the audio side about 15 times
/// a second without rebuilding the desk (UI-39). Clones share the same bars.
#[derive(Clone, Debug)]
pub struct Meter {
    pub(crate) bars: [Live<f32>; 6],
    /// The same loudness as one value, 0–1, for the wide level in Settings.
    pub(crate) level: Live<f32>,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            bars: std::array::from_fn(|_| Live::new(0.0)),
            level: Live::new(0.0),
        }
    }
}

impl Meter {
    /// Light the bars from the left for a loudness of 0–1.
    pub fn set(&self, level: f32) {
        self.level.set(level.clamp(0.0, 1.0));
        let lit = level.clamp(0.0, 1.0) * self.bars.len() as f32;
        self.show(std::array::from_fn(|i| lit - i as f32));
    }

    /// Set every bar, 0–1.
    pub fn show(&self, bars: [f32; 6]) {
        for (bar, v) in self.bars.iter().zip(bars) {
            bar.set(v.clamp(0.0, 1.0) * METER_H);
        }
    }

    /// The loudness last set, 0–1.
    pub fn level(&self) -> f32 {
        self.level.get()
    }

    /// Every bar, 0–1.
    pub fn bars(&self) -> [f32; 6] {
        std::array::from_fn(|i| self.bars[i].get() / METER_H)
    }
}

/// A phrase in a transcript segment that produced a detection (UI-35).
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Byte range in the segment text.
    pub start: usize,
    pub end: usize,
    pub passage: Passage,
}

#[derive(Clone, Debug)]
pub struct Listening {
    pub provider: String,
    pub latency_ms: Option<u32>,
    pub bar: Bar,
    pub mic: Mic,
    /// Problems the operator should know about, most urgent first.
    pub notes: BTreeMap<Note, String>,
    pub meter: Meter,
    /// The run the bar, notes and meter are about. News from any other run is ignored.
    pub run: Option<RunId>,
    /// Marks by utterance id (`Core` segments carry only text).
    pub marks: BTreeMap<u64, Vec<Mark>>,
}

impl Default for Listening {
    fn default() -> Self {
        Self {
            provider: "Deepgram".into(),
            latency_ms: None,
            bar: Bar::Idle,
            mic: Mic::Good,
            notes: BTreeMap::new(),
            meter: Meter::default(),
            run: None,
            marks: BTreeMap::new(),
        }
    }
}

impl Listening {
    /// Listening was asked for or stopped: show it at once, before the service has caught up.
    pub fn asked(&mut self, on: bool, now: Millis) {
        let bar = if on {
            Bar::Connecting
        } else {
            self.bar.since().map_or(Bar::Idle, |at| Bar::Stopped { ms: since(now, at) })
        };
        self.end(bar);
    }

    /// The run is over; nothing about it stays on screen except `bar`.
    pub fn end(&mut self, bar: Bar) {
        self.bar = bar;
        self.run = None;
        self.mic = Mic::Good;
        self.notes.clear();
        self.meter.set(0.0);
    }
}

/// Whole milliseconds from `at` to `now`.
pub fn since(now: Millis, at: Millis) -> u64 {
    now.0.saturating_sub(at.0)
}

/// "now", "40 s", "6 min", "2 h" (UI-48).
pub fn ago(now: Millis, at: Millis) -> String {
    match since(now, at) / 1000 {
        0..10 => "now".into(),
        s @ 10..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min", s / 60),
        s => format!("{} h", s / 3600),
    }
}

/// mm:ss, h:mm:ss after an hour (UI-37).
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_lights_from_the_left() {
        let m = Meter::default();
        m.set(0.5);
        assert_eq!(m.bars(), [1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        m.set(2.0);
        assert_eq!(m.bars(), [1.0; 6]);
    }

    #[test]
    fn times_read_like_the_spec() {
        let at = |s: u64| Millis(s * 1000);
        assert_eq!(ago(at(100), at(95)), "now");
        assert_eq!(ago(at(100), at(60)), "40 s");
        assert_eq!(ago(at(1000), at(640)), "6 min");
        assert_eq!(clock((32 * 60 + 14) * 1000), "32:14");
        assert_eq!(clock(3_734_000), "1:02:14");
    }
}
