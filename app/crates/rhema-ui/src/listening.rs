//! What the desk shows about listening that `Core` does not hold: the listening bar, meter, provider
//! and the marked phrases in the transcript. Written only by service events and the Start / Stop
//! button. The transcript itself and both detection lists are read from `Core::feeds`.

use std::collections::BTreeMap;

use rhema_core::{Millis, Passage};

/// Listening bar state (UI-37).
#[derive(Clone, Debug, PartialEq)]
pub enum Bar {
    /// Never started this session.
    Idle,
    Connecting,
    Listening {
        since: Millis,
    },
    QuietMic {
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
        matches!(
            self,
            Bar::Connecting
                | Bar::Listening { .. }
                | Bar::QuietMic { .. }
                | Bar::Reconnecting { .. }
        )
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

#[derive(Clone, Debug, PartialEq)]
pub struct Listening {
    pub provider: String,
    pub latency_ms: Option<u32>,
    pub bar: Bar,
    /// Six meter levels, 0–1 (UI-37).
    pub level: [f32; 6],
    /// Marks by utterance id (`Core` segments carry only text).
    pub marks: BTreeMap<u64, Vec<Mark>>,
}

impl Default for Listening {
    fn default() -> Self {
        Self {
            provider: "Deepgram".into(),
            latency_ms: None,
            bar: Bar::Idle,
            level: [0.0; 6],
            marks: BTreeMap::new(),
        }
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
    fn times_read_like_the_spec() {
        let at = |s: u64| Millis(s * 1000);
        assert_eq!(ago(at(100), at(95)), "now");
        assert_eq!(ago(at(100), at(60)), "40 s");
        assert_eq!(ago(at(1000), at(640)), "6 min");
        assert_eq!(clock((32 * 60 + 14) * 1000), "32:14");
        assert_eq!(clock(3_734_000), "1:02:14");
    }
}
