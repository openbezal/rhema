//! Read models pushed in by services (STT, detection): the transcript, listening status, and the
//! two detection lists. `Core` does not carry these yet (ARCH §3 lists detections in `Core`);
//! until it does they live here, written only by service events and by the detection sections'
//! own Clear / dismiss, never by views.

use std::collections::HashMap;

use rhema_core::Passage;

/// Listening bar state (UI-37).
#[derive(Clone, Debug, PartialEq)]
pub enum Listen {
    /// Never started this session.
    Idle,
    Connecting,
    /// Started at `since` seconds on the feed clock.
    Listening {
        since: f64,
    },
    QuietMic {
        since: f64,
    },
    Reconnecting {
        since: f64,
    },
    /// Not transcribing, with the reason shown inline.
    Error(String),
    /// Stopped after a session that ran `secs`.
    Stopped {
        secs: f64,
    },
}

impl Listen {
    pub fn is_running(&self) -> bool {
        matches!(
            self,
            Listen::Connecting
                | Listen::Listening { .. }
                | Listen::QuietMic { .. }
                | Listen::Reconnecting { .. }
        )
    }
}

/// A phrase in a transcript line that produced a detection (UI-35).
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Byte range in the line.
    pub start: usize,
    pub end: usize,
    pub passage: Passage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptLine {
    pub text: String,
    pub marks: Vec<Mark>,
}

/// One detection card (UI-48).
#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub id: u64,
    pub passage: Passage,
    /// A real score in 0–1, or `None` for a keyword-only match (UI-53).
    pub confidence: Option<f32>,
    /// Feed-clock seconds when it was detected.
    pub at: f64,
    /// The transcript snippet, shown when it differs from the verse text (UI-51).
    pub heard: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Direct,
    Paraphrase,
}

/// Where a queue row came from and when, for its meta line (UI-40). Keyed by `QueueItem::id`.
#[derive(Clone, Debug, PartialEq)]
pub struct QueueMeta {
    pub at: f64,
    pub source: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feeds {
    /// Seconds on the feed clock (the app clock while running; fixed in snapshots).
    pub now: f64,
    pub provider: String,
    pub latency_ms: Option<u32>,
    pub listen: Listen,
    /// Six meter levels, 0–1 (UI-37).
    pub level: [f32; 6],
    pub transcript: Vec<TranscriptLine>,
    /// The line still being spoken.
    pub partial: Option<TranscriptLine>,
    pub direct: Vec<Detection>,
    pub paraphrases: Vec<Detection>,
    pub queue_meta: HashMap<u64, QueueMeta>,
    /// Last cleared section, restorable for 8 s (UI-66).
    pub undo: Option<(Section, Vec<Detection>, f64)>,
    next_id: u64,
}

impl Default for Feeds {
    fn default() -> Self {
        Self {
            now: 0.0,
            provider: "Deepgram".into(),
            latency_ms: None,
            listen: Listen::Idle,
            level: [0.0; 6],
            transcript: Vec::new(),
            partial: None,
            direct: Vec::new(),
            paraphrases: Vec::new(),
            queue_meta: HashMap::new(),
            undo: None,
            next_id: 1,
        }
    }
}

/// UI-55 / UI-59 capacity.
pub const MAX_DETECTIONS: usize = 25;

impl Feeds {
    /// A new detection arrives: newest first, bounded.
    pub fn push(
        &mut self,
        section: Section,
        passage: Passage,
        confidence: Option<f32>,
        heard: Option<String>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let d = Detection {
            id,
            passage,
            confidence,
            at: self.now,
            heard,
        };
        let list = self.list_mut(section);
        list.retain(|x| !x.passage.same_as(&passage));
        list.insert(0, d);
        list.truncate(MAX_DETECTIONS);
        id
    }

    pub fn list(&self, section: Section) -> &[Detection] {
        match section {
            Section::Direct => &self.direct,
            Section::Paraphrase => &self.paraphrases,
        }
    }

    fn list_mut(&mut self, section: Section) -> &mut Vec<Detection> {
        match section {
            Section::Direct => &mut self.direct,
            Section::Paraphrase => &mut self.paraphrases,
        }
    }

    pub fn dismiss(&mut self, section: Section, id: u64) {
        self.list_mut(section).retain(|d| d.id != id);
    }

    pub fn clear(&mut self, section: Section) {
        let items = std::mem::take(self.list_mut(section));
        if !items.is_empty() {
            self.undo = Some((section, items, self.now));
        }
    }

    pub fn undo_clear(&mut self) -> bool {
        match self.undo.take() {
            Some((section, items, at)) if self.now - at <= 8.0 => {
                *self.list_mut(section) = items;
                true
            }
            _ => false,
        }
    }
}

/// "now", "40 s", "6 min", "2 h" (UI-48).
pub fn ago(now: f64, at: f64) -> String {
    let s = (now - at).max(0.0);
    if s < 10.0 {
        "now".into()
    } else if s < 60.0 {
        format!("{} s", s as u64)
    } else if s < 3600.0 {
        format!("{} min", (s / 60.0) as u64)
    } else {
        format!("{} h", (s / 3600.0) as u64)
    }
}

/// mm:ss, h:mm:ss after an hour (UI-37).
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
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
        assert_eq!(ago(100.0, 95.0), "now");
        assert_eq!(ago(100.0, 60.0), "40 s");
        assert_eq!(ago(1000.0, 640.0), "6 min");
        assert_eq!(clock(32.0 * 60.0 + 14.0), "32:14");
        assert_eq!(clock(3734.0), "1:02:14");
    }
}
