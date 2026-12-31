//! Detection lists and the transcript, held in `Core` so every view, the remote and the journal read
//! one copy (ARCH §3). Rules: UI-50…65 (lists), CTL §1 (`detections.*`, `suggestions.apply`).
//!
//! Nothing here reads a clock: every time is a [`Millis`] handed in by the caller.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::ident::Passage;

/// Monotonic milliseconds since app start, supplied by the caller of `Core::apply_at`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Millis(pub u64);

impl Millis {
    pub fn plus(self, ms: u64) -> Millis {
        Millis(self.0.saturating_add(ms))
    }
}

/// One successful transcription start; events from another run are dropped (ARCH §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RunId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CardKind {
    Direct,
    Paraphrase,
}

/// A real score or an honest label; never an invented number (UI-53).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    /// Confidence in thousandths (0–1000).
    Confidence(u16),
    /// Keyword-only match with no meaningful percentage.
    Keyword,
}

/// A detection as produced by the detector, before `Core` gives it an id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardIn {
    pub passage: Passage,
    pub score: Score,
    /// The transcript snippet that matched, when it differs from the verse (UI-51).
    pub heard: Option<Arc<str>>,
    /// Why a paraphrase matched (DET reason), shown on hover.
    pub reason: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: u64,
    pub kind: CardKind,
    pub passage: Passage,
    pub score: Score,
    pub heard: Option<Arc<str>>,
    pub reason: Option<Arc<str>>,
    pub first_at: Millis,
    pub last_at: Millis,
    /// Shown on screen at least once; a withdrawn card that was presented is kept.
    pub presented: bool,
}

/// Paraphrase list limits (UI-59).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParaphraseLimits {
    pub capacity: usize,
    pub retain_ms: u64,
}

impl Default for ParaphraseLimits {
    fn default() -> Self {
        Self { capacity: 25, retain_ms: 5_000 }
    }
}

/// One transcript segment (a partial or a final).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Provider utterance id; a final re-delivered with a known id is ignored.
    pub utterance: u64,
    pub text: Arc<str>,
    /// Offsets on the session timeline.
    pub start_ms: u64,
    pub end_ms: u64,
    /// Re-sent after a reconnect; never drives presentation.
    pub replayed: bool,
}

pub const DIRECT_CAPACITY: usize = 25;
pub const DISMISS_MS: u64 = 10_000;
pub const UNDO_MS: u64 = 8_000;
/// How long after a list changes by itself a number key still means the order shown before the
/// change: about the time it takes to read a card and press its key.
pub const NUMBER_GUARD_MS: u64 = 700;
/// Finals kept in memory for the view; the journal keeps all of them.
pub const TRANSCRIPT_KEEP: usize = 400;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transcript {
    pub finals: VecDeque<Segment>,
    pub partial: Option<Segment>,
}

/// One section emptied by Clear, kept for Undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cleared {
    kind: CardKind,
    cards: Vec<Card>,
    /// Paraphrase updates that were still waiting to be applied.
    pending: Vec<CardIn>,
    at: Millis,
    /// Sections emptied by the same Clear share this number.
    clear_no: u64,
}

/// The order a list was in from `since` until the next entry.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    since: Millis,
    order: Vec<Passage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Feeds {
    /// Newest first, at most [`DIRECT_CAPACITY`] (UI-55).
    pub direct: Vec<Card>,
    /// Set while the operator is using the Direct references list (UI-55). Only the visible list is
    /// held: Auto and Follow act on `Input::Detected`, which never waits.
    pub direct_frozen: bool,
    /// Cards heard while held, newest first; one may repeat a verse already listed.
    pub(crate) direct_pending: Vec<Card>,
    /// Listed cards withdrawn while held; they go when the list is released.
    pub(crate) direct_withdrawn: Vec<Passage>,
    /// Newest first; a card keeps its place once shown (UI-59, stable order).
    pub paraphrases: Vec<Card>,
    /// Set while the pointer, a held press, scrolling or focus is in the Paraphrases list (UI-60).
    pub paraphrases_frozen: bool,
    /// The newest batch that arrived while frozen.
    pub(crate) pending: Option<Vec<CardIn>>,
    pub limits: ParaphraseLimits,
    /// What was heard with the Bible desk in front; the journal keeps it.
    pub transcript: Transcript,
    /// What was heard with the Songs desk in front: the singing. Never saved (SONG-72).
    pub sung: Transcript,
    pub(crate) dismissed: Vec<(CardKind, Passage, Millis)>,
    /// At most one entry per section.
    pub(crate) cleared: Vec<Cleared>,
    clear_no: u64,
    /// Recent orders of each list, oldest first; see [`NUMBER_GUARD_MS`].
    shown_direct: VecDeque<Shown>,
    shown_paraphrases: VecDeque<Shown>,
    next_id: u64,
}

impl Feeds {
    pub(crate) fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// "Apply updates (N)": pending items not already visible (UI-61).
    pub fn pending_count(&self) -> usize {
        self.pending
            .as_ref()
            .map(|b| b.iter().filter(|c| !self.paraphrases.iter().any(|v| v.passage.same_as(&c.passage))).count())
            .unwrap_or(0)
    }

    /// "Apply updates (N)" for Direct references: verses heard while held that are not listed yet.
    pub fn direct_pending_count(&self) -> usize {
        self.direct_pending.iter().filter(|c| !self.direct.iter().any(|d| d.passage.same_as(&c.passage))).count()
    }

    pub fn list(&self, kind: CardKind) -> &[Card] {
        match kind {
            CardKind::Direct => &self.direct,
            CardKind::Paraphrase => &self.paraphrases,
        }
    }

    /// Whether this section was cleared recently enough to bring back (UI-66).
    pub fn can_undo_clear(&self, kind: CardKind, now: Millis) -> bool {
        self.cleared.iter().any(|c| c.kind == kind && now < c.at.plus(UNDO_MS))
    }

    /// The passage the n-th (1-based) card had when the operator could last have read the list: a
    /// change younger than [`NUMBER_GUARD_MS`] is ignored unless the earlier list had no n-th card.
    pub(crate) fn numbered(&self, kind: CardKind, n: u8, now: Millis) -> Option<Passage> {
        let i = (n as usize).checked_sub(1)?;
        let shown = match kind {
            CardKind::Direct => &self.shown_direct,
            CardKind::Paraphrase => &self.shown_paraphrases,
        };
        shown
            .iter()
            .rev()
            .find(|s| s.since.plus(NUMBER_GUARD_MS) <= now)
            .or(shown.front())
            .and_then(|s| s.order.get(i).copied())
            .or_else(|| self.list(kind).get(i).map(|c| c.passage))
    }

    /// Record the current order of both lists. The operator already knows about a change they made
    /// themselves, so that one takes effect for number keys at once.
    pub(crate) fn note_order(&mut self, now: Millis, by_operator: bool) {
        for (list, shown) in
            [(&self.direct, &mut self.shown_direct), (&self.paraphrases, &mut self.shown_paraphrases)]
        {
            let same = shown.back().is_some_and(|s| s.order.iter().eq(list.iter().map(|c| &c.passage)));
            if !same {
                if by_operator {
                    shown.clear();
                }
                shown.push_back(Shown { since: now, order: list.iter().map(|c| c.passage).collect() });
            }
            while shown.get(1).is_some_and(|s| s.since.plus(NUMBER_GUARD_MS) <= now) {
                shown.pop_front();
            }
        }
    }

    pub fn card(&self, id: u64) -> Option<&Card> {
        self.direct.iter().chain(&self.paraphrases).find(|c| c.id == id)
    }

    fn suppressed(&self, kind: CardKind, p: &Passage, now: Millis) -> bool {
        self.dismissed.iter().any(|(k, d, until)| *k == kind && d.same_as(p) && now < *until)
    }

    pub(crate) fn expire(&mut self, now: Millis) {
        self.dismissed.retain(|(_, _, until)| now < *until);
        self.cleared.retain(|c| now < c.at.plus(UNDO_MS));
        if !self.paraphrases_frozen {
            let keep = self.limits.retain_ms;
            self.paraphrases.retain(|c| now < c.last_at.plus(keep));
        }
    }

    /// A new or repeated direct reference goes to the top; returns false if suppressed.
    pub(crate) fn add_direct(&mut self, c: CardIn, now: Millis) -> bool {
        if self.suppressed(CardKind::Direct, &c.passage, now) {
            return false;
        }
        self.direct_withdrawn.retain(|p| !p.same_as(&c.passage));
        // An empty list has nothing to hold still.
        let held = self.direct_frozen && !self.direct.is_empty();
        if !held {
            self.apply_direct();
        }
        // While held, a card already listed stays where it is and its repeat waits.
        let known = if held { &mut self.direct_pending } else { &mut self.direct };
        let card = match known.iter().position(|d| d.passage.same_as(&c.passage)) {
            Some(i) => {
                let mut old = known.remove(i);
                old.score = c.score;
                old.heard = c.heard.or(old.heard);
                old.last_at = now;
                old
            }
            None => Card {
                id: self.id(),
                kind: CardKind::Direct,
                passage: c.passage,
                score: c.score,
                heard: c.heard,
                reason: c.reason,
                first_at: now,
                last_at: now,
                presented: false,
            },
        };
        let list = if held { &mut self.direct_pending } else { &mut self.direct };
        list.insert(0, card);
        list.truncate(DIRECT_CAPACITY);
        true
    }

    /// Bring the held list up to date: drop what was withdrawn, then add what was heard, in order.
    pub(crate) fn apply_direct(&mut self) -> bool {
        let gone = std::mem::take(&mut self.direct_withdrawn);
        let heard = std::mem::take(&mut self.direct_pending);
        if gone.is_empty() && heard.is_empty() {
            return false;
        }
        self.direct.retain(|c| c.presented || !gone.iter().any(|p| p.same_as(&c.passage)));
        for mut c in heard.into_iter().rev() {
            if let Some(i) = self.direct.iter().position(|d| d.passage.same_as(&c.passage)) {
                let old = self.direct.remove(i);
                c = Card { id: old.id, first_at: old.first_at, presented: old.presented || c.presented, ..c };
            }
            self.direct.insert(0, c);
        }
        self.direct.truncate(DIRECT_CAPACITY);
        true
    }

    /// Drop a card shown on a partial that its final did not confirm, unless it was presented.
    pub(crate) fn withdraw(&mut self, p: &Passage) -> bool {
        let goes = |c: &Card| !c.presented && c.passage.same_as(p);
        if self.direct_frozen {
            if let Some(i) = self.direct_pending.iter().position(goes) {
                self.direct_pending.remove(i);
                return true;
            }
            // Taking a listed card out now would move the ones below it under the pointer.
            let listed = self.direct.iter().any(goes);
            if listed {
                self.direct_withdrawn.push(*p);
            }
            return listed;
        }
        let before = self.direct.len();
        self.direct.retain(|c| !goes(c));
        before != self.direct.len()
    }

    /// A paraphrase batch: applied now, or held while the list is frozen (UI-60/61).
    pub(crate) fn add_paraphrases(&mut self, batch: Vec<CardIn>, now: Millis) {
        let batch: Vec<CardIn> =
            batch.into_iter().filter(|c| !self.suppressed(CardKind::Paraphrase, &c.passage, now)).collect();
        if batch.is_empty() {
            return;
        }
        if self.paraphrases_frozen && !self.paraphrases.is_empty() {
            let merged = match self.pending.take() {
                // Newest batch leads; earlier pending items not in it are kept behind it.
                Some(old) => {
                    let mut m = batch;
                    for o in old {
                        if !m.iter().any(|n| n.passage.same_as(&o.passage)) {
                            m.push(o);
                        }
                    }
                    m
                }
                None => batch,
            };
            self.pending = Some(merged);
        } else {
            self.merge_paraphrases(batch, now);
        }
    }

    /// Stable merge: a card already on screen keeps its place and only refreshes its score and
    /// last-heard time; new cards enter at the top in the batch's relevance order. Over capacity,
    /// the least recently heard cards go first. Nothing the operator is looking at moves.
    fn merge_paraphrases(&mut self, batch: Vec<CardIn>, now: Millis) {
        let mut fresh = Vec::new();
        for c in batch {
            if let Some(o) = self.paraphrases.iter_mut().find(|o| o.passage.same_as(&c.passage)) {
                o.score = c.score;
                o.heard = c.heard.or(o.heard.take());
                o.reason = c.reason.or(o.reason.take());
                o.last_at = now;
            } else if !fresh.iter().any(|f: &Card| f.passage.same_as(&c.passage)) {
                let id = self.id();
                fresh.push(Card {
                    id,
                    kind: CardKind::Paraphrase,
                    passage: c.passage,
                    score: c.score,
                    heard: c.heard,
                    reason: c.reason,
                    first_at: now,
                    last_at: now,
                    presented: false,
                });
            }
        }
        fresh.append(&mut self.paraphrases);
        let cap = self.limits.capacity;
        while fresh.len() > cap {
            // Evict the least recently heard; ties go to the lowest card (oldest on screen).
            let (i, _) = fresh
                .iter()
                .enumerate()
                .rev()
                .min_by_key(|(_, c)| c.last_at)
                .expect("non-empty");
            fresh.remove(i);
        }
        self.paraphrases = fresh;
    }

    pub(crate) fn apply_pending(&mut self, now: Millis) -> bool {
        match self.pending.take() {
            Some(batch) => {
                self.merge_paraphrases(batch, now);
                true
            }
            None => false,
        }
    }

    pub(crate) fn dismiss(&mut self, id: u64, now: Millis) -> bool {
        for (kind, list) in [(CardKind::Direct, &mut self.direct), (CardKind::Paraphrase, &mut self.paraphrases)] {
            if let Some(i) = list.iter().position(|c| c.id == id) {
                let c = list.remove(i);
                self.dismissed.push((kind, c.passage, now.plus(DISMISS_MS)));
                // A repeat waiting for release must not bring it straight back.
                match kind {
                    CardKind::Direct => self.direct_pending.retain(|p| !p.passage.same_as(&c.passage)),
                    CardKind::Paraphrase => {
                        if let Some(b) = &mut self.pending {
                            b.retain(|p| !p.passage.same_as(&c.passage));
                        }
                    }
                }
                return true;
            }
        }
        false
    }

    /// Empty one section, or both with `None`.
    pub(crate) fn clear(&mut self, which: Option<CardKind>, now: Millis) -> bool {
        self.clear_no += 1;
        let mut did = false;
        for kind in [CardKind::Direct, CardKind::Paraphrase] {
            if which.is_some_and(|w| w != kind) || self.list(kind).is_empty() {
                continue;
            }
            let (cards, pending) = match kind {
                CardKind::Direct => {
                    // Whatever was waiting is cleared with the list, and comes back with it.
                    self.apply_direct();
                    (std::mem::take(&mut self.direct), Vec::new())
                }
                CardKind::Paraphrase => {
                    (std::mem::take(&mut self.paraphrases), self.pending.take().unwrap_or_default())
                }
            };
            self.cleared.retain(|c| c.kind != kind);
            self.cleared.push(Cleared { kind, cards, pending, at: now, clear_no: self.clear_no });
            did = true;
        }
        did
    }

    /// Bring back one section, or with `None` whatever the last Clear emptied.
    pub(crate) fn undo_clear(&mut self, which: Option<CardKind>, now: Millis) -> bool {
        self.cleared.retain(|c| now < c.at.plus(UNDO_MS));
        let last = self.cleared.iter().map(|c| c.clear_no).max();
        let (back, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.cleared)
            .into_iter()
            .partition(|c| which.map_or(Some(c.clear_no) == last, |w| w == c.kind));
        self.cleared = keep;
        let did = !back.is_empty();
        for c in back {
            // Anything that arrived after the clear stays on top.
            match c.kind {
                CardKind::Direct => restore(&mut self.direct, c.cards, DIRECT_CAPACITY),
                CardKind::Paraphrase => {
                    restore(&mut self.paraphrases, c.cards, self.limits.capacity);
                    self.add_paraphrases(c.pending, now);
                }
            }
        }
        did
    }

    /// Mark every card for `p` as presented (drives "On air" history and withdraw protection).
    pub(crate) fn mark_presented(&mut self, p: &Passage) {
        for c in self.direct.iter_mut().chain(&mut self.direct_pending).chain(&mut self.paraphrases) {
            if c.passage.same_as(p) {
                c.presented = true;
            }
        }
    }

    /// Returns the final when it is new and belongs in the journal. A phrase that began on one desk
    /// and ends on the other is kept where it ends.
    pub(crate) fn transcript(&mut self, seg: Segment, is_final: bool, sung: bool) -> Option<Segment> {
        if self.transcript.finals.iter().chain(&self.sung.finals).any(|f| f.utterance == seg.utterance) {
            return None;
        }
        let (t, other) = if sung { (&mut self.sung, &mut self.transcript) } else { (&mut self.transcript, &mut self.sung) };
        other.partial = None;
        if !is_final {
            t.partial = Some(seg);
            return None;
        }
        if t.partial.as_ref().is_some_and(|p| p.utterance == seg.utterance) {
            t.partial = None;
        }
        t.finals.push_back(seg.clone());
        while t.finals.len() > TRANSCRIPT_KEEP {
            t.finals.pop_front();
        }
        (!sung).then_some(seg)
    }

    pub(crate) fn reset(&mut self) {
        let limits = self.limits;
        let next_id = self.next_id;
        *self = Feeds { limits, next_id, ..Feeds::default() };
    }
}

/// Put cleared cards back behind anything that arrived since, without duplicates.
fn restore(list: &mut Vec<Card>, old: Vec<Card>, cap: usize) {
    for o in old {
        if !list.iter().any(|n| n.passage.same_as(&o.passage)) {
            list.push(o);
        }
    }
    list.truncate(cap);
}
