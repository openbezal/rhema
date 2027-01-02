//! What the app brings back at launch: saved preferences (06-data §4.10) and a session left open by
//! a crash or a normal quit (STT-63). Neither ever touches Live or puts anything on air.

use std::sync::Arc;

use super::*;
use crate::feeds::{Card, CardIn, DIRECT_CAPACITY, ParaphraseLimits, Segment, TRANSCRIPT_KEEP};

/// Saved preferences. `None` keeps what `Core` already has. Follow is not here: it starts off on
/// every launch (ARCH-12).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub primary: Option<TranslationCode>,
    /// Outer `None`: not saved. `Some(None)`: saved as "no second translation".
    pub secondary: Option<Option<TranslationCode>>,
    pub auto: Option<bool>,
    /// Thousandths, clamped to 500–1000.
    pub detect_threshold: Option<u16>,
    /// Trusted as saved: the installed themes may not be known yet.
    pub main_theme: Option<Arc<str>>,
    pub limits: Option<ParaphraseLimits>,
    pub clear_mode: Option<ClearMode>,
    pub book_names: Option<BookNames>,
}

/// A detection as it was listed before the restart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedCard {
    pub card: CardIn,
    pub first_at: Millis,
    pub last_at: Millis,
}

/// A session to continue, oldest transcript line first and lists in the order they were shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedSession {
    pub transcript: Vec<Segment>,
    pub queue: Vec<(Passage, QueueOrigin, Millis)>,
    pub direct: Vec<SavedCard>,
    pub paraphrases: Vec<SavedCard>,
}

impl Core {
    pub(super) fn load_preferences(&mut self, p: Preferences, bible: &dyn VerseLookup) {
        let old = (self.primary.clone(), self.secondary.clone(), self.book_names.clone());
        if let Some(names) = p.book_names {
            self.book_names = names;
        }
        if let Some(code) = p.primary.filter(|c| bible.has_translation(c)) {
            self.primary = code;
        }
        if let Some(code) = p.secondary {
            self.secondary = code.filter(|c| bible.has_translation(c));
        }
        if self.secondary.as_ref() == Some(&self.primary) {
            self.secondary = None;
        }
        if old != (self.primary.clone(), self.secondary.clone(), self.book_names.clone()) {
            self.rerender_live(bible);
        }
        if let Some(auto) = p.auto.filter(|a| *a != self.auto) {
            self.auto = auto;
            self.auto_epoch += 1;
        }
        if let Some(v) = p.detect_threshold.map(|v| v.clamp(500, 1000)) {
            self.detect_threshold = v;
            self.effects.push(Effect::DetectThreshold(v));
        }
        if let Some(t) = p.main_theme {
            self.main_theme = Some(t.clone());
            self.effects.push(Effect::MainTheme(t));
        }
        if let Some(l) = p.limits {
            self.feeds.limits = l;
        }
        if let Some(m) = p.clear_mode {
            self.clear_mode = m;
        }
    }

    /// Puts a saved session behind anything that has already arrived in this one.
    pub(super) fn restore_session(&mut self, saved: SavedSession, bible: &dyn VerseLookup) {
        let skip = saved.transcript.len().saturating_sub(TRANSCRIPT_KEEP);
        for seg in saved.transcript.into_iter().skip(skip).rev() {
            if self.feeds.transcript.finals.len() < TRANSCRIPT_KEEP {
                self.feeds.transcript.finals.push_front(seg);
            }
        }
        let newer = std::mem::take(&mut self.queue);
        let active = self.queue_active;
        for (passage, origin, added_at) in saved.queue {
            if !self.queue.iter().chain(&newer).any(|q| q.passage.same_as(&passage)) {
                let id = self.next_id;
                self.next_id += 1;
                self.queue.push(QueueItem { id, passage, origin, added_at });
            }
        }
        self.queue.extend(newer);
        self.queue_active = active;
        for (kind, cards) in [(CardKind::Direct, saved.direct), (CardKind::Paraphrase, saved.paraphrases)] {
            for s in cards {
                let known = self.feeds.list(kind).iter().any(|c| c.passage.same_as(&s.card.passage));
                if known || self.resolve(s.card.passage, bible).is_none() {
                    continue;
                }
                self.feeds.push_restored(kind, s);
            }
        }
    }
}

impl crate::feeds::Feeds {
    /// Adds a saved card under everything already listed, if there is room.
    fn push_restored(&mut self, kind: CardKind, s: SavedCard) {
        let room = match kind {
            CardKind::Direct => DIRECT_CAPACITY,
            CardKind::Paraphrase => self.limits.capacity,
        };
        if self.list(kind).len() >= room {
            return;
        }
        let card = Card {
            id: self.id(),
            kind,
            passage: s.card.passage,
            score: s.card.score,
            heard: s.card.heard,
            reason: s.card.reason,
            first_at: s.first_at,
            last_at: s.last_at,
            presented: false,
        };
        match kind {
            CardKind::Direct => self.direct.push(card),
            CardKind::Paraphrase => self.paraphrases.push(card),
        }
    }
}
