//! The detection actor (DET-01 – DET-06, DET-70 – DET-76, §1 speculative partials). One instance
//! owns all detection state; the app runs it on its own ordered worker and replays use another
//! instance of the same type.

use std::collections::VecDeque;
use std::sync::Arc;

pub use rhema_core::RunId;
use rhema_core::{
    AutoKind, Input as CoreInput, Passage, PassageRef, Seen, SessionRev, TranslationCode,
    VerseLookup,
};

use crate::clock::{Clock, Millis};
use crate::commands;
use crate::direct::{self, Context, Origin, Windows};
use crate::paraphrase::{self, ParaphraseCard, ParaphraseJob, PassageSearch};
use crate::parse::{self, Exists};
use crate::reading::{self, AdvanceCause, Reading, ReadingEvent};
use crate::text;

/// Per-VerseKey duplicate window (DET-73).
pub const DEDUP_MS: Millis = 2_500;

/// A Deepgram partial or final.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcript {
    pub session: SessionRev,
    pub run: RunId,
    pub utterance: u64,
    pub seq: u32,
    pub text: String,
    pub is_final: bool,
}

/// Detection settings. Thresholds survive a reset (DET-03).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Primary translation: validation and card text (DET-50).
    pub primary: TranslationCode,
    /// Cards below this are dropped (DET-72, 0.30–0.95).
    pub floor: f32,
    /// Cards at or above this are auto-act eligible (DET-72, 0.70–0.99).
    pub auto_threshold: f32,
    /// Follow the reading (DET-81, default on).
    pub follow_reading: bool,
    /// Voice translation switching (DET-100; behind a flag, default off — open question 2).
    pub voice_translation: bool,
    pub windows: Windows,
    /// Reading pause (DET-83).
    pub reading_timeout_ms: Millis,
    /// Live paraphrase list limit (§3).
    pub paraphrase_limit: usize,
}

impl Settings {
    pub fn new(primary: TranslationCode) -> Self {
        Self {
            primary,
            floor: 0.45,
            auto_threshold: 0.80,
            follow_reading: true,
            voice_translation: false,
            windows: Windows::default(),
            reading_timeout_ms: 180_000,
            paraphrase_limit: 10,
        }
    }
}

/// Messages to the actor.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Transcript(Transcript),
    /// New session: clear context, reading, history and dedup; keep settings (DET-03).
    Reset {
        session: SessionRev,
    },
    /// A transcription restart under the same session (DET-03).
    RunStarted {
        run: RunId,
    },
    /// The operator presented a verse; seeds reading mode (DET-80 b).
    OperatorPresent {
        session: SessionRev,
        passage: Passage,
    },
    /// The primary translation changed (operator or voice switch confirmed by Core).
    SetPrimary(TranslationCode),
    /// The operator stopped following the reading; the next accepted reference starts it again.
    StopReading,
    SetSettings(Settings),
}

/// A direct-reference card with verified primary text.
#[derive(Clone, Debug, PartialEq)]
pub struct DirectCard {
    pub passage: Passage,
    pub translation: TranslationCode,
    /// Text of each verse of `passage` in order, never empty; verses the translation omits inside a range are skipped (DET-52).
    pub text: Vec<Arc<str>>,
    pub confidence: f32,
    pub origin: Origin,
    /// Confidence ≥ the auto threshold (DET-72).
    pub auto_eligible: bool,
    /// The batch's Auto target: highest confidence, ties to the latest spoken (DET-74).
    pub auto_target: bool,
}

/// What the actor emits.
#[derive(Clone, Debug, PartialEq)]
pub enum DetectionEvent {
    Direct(DirectCard),
    /// A card first shown on a partial is absent from its final; drop it unless presented (§1).
    Withdrawn {
        passage: Passage,
    },
    Paraphrase(ParaphraseCard),
    Reading(ReadingEvent),
    TranslationSwitch {
        code: TranslationCode,
    },
    /// A translation command named a translation that is not installed (DET-103).
    TranslationUnavailable {
        name: String,
    },
}

/// An event tagged with the revision it was produced under (DET-02).
#[derive(Clone, Debug, PartialEq)]
pub struct Emitted {
    pub session: SessionRev,
    pub run: RunId,
    pub utterance: Option<u64>,
    pub from_partial: bool,
    pub event: DetectionEvent,
}

impl Emitted {
    /// The `rhema-core` input for an auto-actable event (the batch's Auto target or a reading
    /// advance), produced while Live was at `seen`. Paraphrases never auto-act (DET-66).
    pub fn core_input(&self, seen: Seen) -> Option<CoreInput> {
        let (passage, kind) = match &self.event {
            DetectionEvent::Direct(c) if c.auto_target => (c.passage, AutoKind::Detection),
            DetectionEvent::Reading(ReadingEvent::Advance { passage, .. }) => {
                (*passage, AutoKind::Reading)
            }
            _ => return None,
        };
        Some(CoreInput::Detected {
            passage,
            kind,
            session: self.session,
            seen,
        })
    }
}

/// What one input produced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub events: Vec<Emitted>,
    /// Paraphrase work for the search worker (DET-06, DET-60).
    pub paraphrase: Option<ParaphraseJob>,
}

struct Validator<'a> {
    bible: &'a dyn VerseLookup,
    primary: &'a TranslationCode,
}

impl Exists for Validator<'_> {
    fn chapter(&self, book: u8, chapter: u16) -> bool {
        PassageRef::new(book, chapter, 1)
            .is_some_and(|r| self.bible.text(self.primary, r).is_some())
    }
    fn verse(&self, book: u8, chapter: u16, verse: u16) -> bool {
        PassageRef::new(book, chapter, verse)
            .is_some_and(|r| self.bible.text(self.primary, r).is_some())
    }
}

/// The detection actor.
pub struct Detector {
    bible: Arc<dyn VerseLookup + Send + Sync>,
    clock: Arc<dyn Clock>,
    settings: Settings,
    session: SessionRev,
    run: RunId,
    ctx: Context,
    reading: Reading,
    recent: VecDeque<(Passage, Millis)>,
    last_partial: Option<(u64, String)>,
    partial_cards: Option<(u64, Vec<Passage>)>,
    finalized: VecDeque<u64>,
}

impl Detector {
    pub fn new(
        bible: Arc<dyn VerseLookup + Send + Sync>,
        clock: Arc<dyn Clock>,
        settings: Settings,
    ) -> Self {
        Self {
            bible,
            clock,
            settings,
            session: SessionRev::default(),
            run: RunId::default(),
            ctx: Context::default(),
            reading: Reading::default(),
            recent: VecDeque::new(),
            last_partial: None,
            partial_cards: None,
            finalized: VecDeque::new(),
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn session(&self) -> SessionRev {
        self.session
    }
    /// Committed direct context (for diagnostics and tests).
    pub fn context(&self) -> &Context {
        &self.ctx
    }
    /// Reading position: verse 1 when staged on a new chapter.
    pub fn reading_position(&self) -> Option<PassageRef> {
        self.reading.position()
    }
    pub fn reading_paused(&self) -> bool {
        self.reading.is_paused()
    }
    pub fn reading_buffer_bytes(&self) -> usize {
        self.reading.buffered_bytes()
    }
    /// Recent accepted references, newest first (≤ 5).
    pub fn history(&self) -> impl Iterator<Item = &Passage> {
        self.ctx.history.iter()
    }

    fn reset_state(&mut self) {
        self.ctx = Context::default();
        self.reading = Reading::default();
        self.recent.clear();
        self.last_partial = None;
        self.partial_cards = None;
        self.finalized.clear();
    }

    /// Handle one input; paraphrase work is returned for the search worker.
    pub fn handle(&mut self, input: Input) -> Output {
        match input {
            Input::Transcript(t) => self.transcript(t),
            Input::Reset { session } => {
                if session >= self.session {
                    self.session = session;
                    self.reset_state();
                }
                Output::default()
            }
            Input::RunStarted { run } => {
                if run > self.run {
                    self.run = run;
                    self.reset_state();
                }
                Output::default()
            }
            Input::OperatorPresent { session, passage } => {
                if session == self.session {
                    let now = self.clock.now_ms();
                    self.reading.start(passage, now);
                }
                Output::default()
            }
            Input::SetPrimary(code) => {
                self.settings.primary = code;
                Output::default()
            }
            Input::StopReading => {
                self.reading = Reading::default();
                Output::default()
            }
            Input::SetSettings(s) => {
                self.settings = s;
                Output::default()
            }
        }
    }

    /// Handle one input and run any paraphrase job inline (replay, tests, manual detect).
    pub fn handle_inline(
        &mut self,
        input: Input,
        search: Option<&dyn PassageSearch>,
    ) -> Vec<Emitted> {
        let out = self.handle(input);
        let mut events = out.events;
        if let (Some(job), Some(search)) = (out.paraphrase, search) {
            for card in paraphrase::run(&job, search, &*self.bible) {
                events.push(Emitted {
                    session: job.session,
                    run: job.run,
                    utterance: Some(job.utterance),
                    from_partial: false,
                    event: DetectionEvent::Paraphrase(card),
                });
            }
        }
        events
    }

    fn deduped(&mut self, p: Passage, now: Millis) -> bool {
        self.recent
            .retain(|(_, at)| now.saturating_sub(*at) < DEDUP_MS);
        self.recent.iter().any(|(q, _)| *q == p)
    }

    fn card(&self, h: &direct::Hit) -> Option<DirectCard> {
        let primary = &self.settings.primary;
        // Same rule as Core: first and last verse must exist; omitted verses inside a range are skipped.
        let text: Vec<_> = rhema_core::verified_texts(&*self.bible, primary, &h.passage)?
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        Some(DirectCard {
            passage: h.passage,
            translation: primary.clone(),
            text,
            confidence: h.confidence,
            origin: h.origin,
            auto_eligible: h.confidence >= self.settings.auto_threshold,
            auto_target: false,
        })
    }

    fn transcript(&mut self, t: Transcript) -> Output {
        // DET-02: drop work from an older session or run; adopt a newer one.
        if t.session < self.session || (t.session == self.session && t.run < self.run) {
            return Output::default();
        }
        if t.session > self.session || t.run > self.run {
            self.session = t.session;
            self.run = t.run;
            self.reset_state();
        }
        if self.finalized.contains(&t.utterance) {
            return Output::default(); // late partial or re-delivered final (RC-113)
        }
        if !t.is_final {
            if self
                .last_partial
                .as_ref()
                .is_some_and(|(u, s)| *u == t.utterance && *s == t.text)
            {
                return Output::default(); // DET-04
            }
            self.last_partial = Some((t.utterance, t.text.clone()));
        }
        let now = self.clock.now_ms();
        let toks = text::tokenize(&t.text);
        let bible = Arc::clone(&self.bible);
        let primary = self.settings.primary.clone();
        let validator = Validator {
            bible: &*bible,
            primary: &primary,
        };
        let analysis = parse::analyse(&toks, &validator);
        let w = self.settings.windows;

        let resolved = if t.is_final {
            direct::resolve(&mut self.ctx, &analysis, now, w, &validator, true)
        } else {
            let mut snapshot = self.ctx.clone();
            direct::resolve(&mut snapshot, &analysis, now, w, &validator, false)
        };

        let mut events: Vec<DetectionEvent> = Vec::new();
        let prior_partial: Vec<Passage> = match &self.partial_cards {
            Some((u, v)) if *u == t.utterance => v.clone(),
            _ => Vec::new(),
        };
        // Withdraw speculative cards the final disagrees with (§1).
        if t.is_final {
            for p in &prior_partial {
                if !resolved.hits.iter().any(|h| h.passage == *p) {
                    events.push(DetectionEvent::Withdrawn { passage: *p });
                    // The card is gone: citing the verse again must show it, not be deduped.
                    self.recent.retain(|(q, _)| q != p);
                }
            }
        }
        let mut cards: Vec<(DirectCard, usize)> = Vec::new();
        let mut accepted: Vec<(Passage, f32)> = Vec::new();
        for h in &resolved.hits {
            if h.confidence < self.settings.floor {
                continue;
            }
            if !t.is_final && h.held {
                continue; // DET-111: no firing mid-number
            }
            let Some(card) = self.card(h) else { continue }; // DET-52
            accepted.push((h.passage, h.confidence));
            if prior_partial.contains(&h.passage) || self.deduped(h.passage, now) {
                continue; // DET-73
            }
            cards.push((card, h.pos));
        }
        // DET-74: Auto target = highest confidence eligible card, ties to the latest spoken.
        let target = cards
            .iter()
            .enumerate()
            .filter(|(_, (c, _))| c.auto_eligible)
            .max_by(|a, b| {
                a.1.0
                    .confidence
                    .total_cmp(&b.1.0.confidence)
                    .then(a.1.1.cmp(&b.1.1))
            })
            .map(|(i, _)| i);
        for (i, (mut card, _)) in cards.into_iter().enumerate() {
            card.auto_target = Some(i) == target;
            self.recent.push_back((card.passage, now));
            if !t.is_final {
                match &mut self.partial_cards {
                    Some((u, v)) if *u == t.utterance => v.push(card.passage),
                    _ => self.partial_cards = Some((t.utterance, vec![card.passage])),
                }
            }
            events.push(DetectionEvent::Direct(card));
        }

        let env = reading::Env {
            bible: &*bible,
            primary: &primary,
            now,
            timeout_ms: self.settings.reading_timeout_ms,
        };
        let names_other_book = |reading_book: Option<u8>| {
            reading_book.is_some_and(|rb| resolved.books.iter().any(|b| *b != rb))
        };
        let mut consumed = !accepted.is_empty();
        if t.is_final {
            let words = text::words(&t.text);
            // Reading handoff from an accepted reference (DET-80, DET-84, DET-85).
            if let Some((p, _)) = accepted.iter().rev().find(|(_, c)| *c >= 0.90) {
                self.reading.start(*p, now);
            } else if let Some((p, _)) = accepted.last() {
                self.reading.sync_to(*p, now);
            } else if !names_other_book(self.reading.book())
                && let Some(nav) = self.reading.navigate(&toks, &env)
            {
                consumed = true;
                if let Some(ev) = nav {
                    events.push(DetectionEvent::Reading(ev));
                }
            }
            // DET-47: previous verse (consumed citations are not re-parsed, DET-85).
            if !consumed && commands::is_previous_verse(&words) {
                consumed = true;
                if let Some(p) = self.ctx.history.front().copied()
                    && let Some(card) = self.card(&direct::Hit {
                        passage: p,
                        confidence: 0.92,
                        origin: Origin::Previous,
                        pos: 0,
                        held: false,
                    })
                    && !self.deduped(p, now)
                {
                    let mut card = card;
                    card.auto_target = card.auto_eligible;
                    self.recent.push_back((p, now));
                    events.push(DetectionEvent::Direct(card));
                }
            }
            // DET-100: voice translation switching, finals only, behind a flag.
            if self.settings.voice_translation
                && let Some(cmd) = commands::translation_command(&words)
            {
                consumed = true;
                let installed = cmd
                    .codes
                    .iter()
                    .filter_map(|c| TranslationCode::new(c).ok())
                    .find(|c| bible.has_translation(c));
                events.push(match installed {
                    Some(code) => DetectionEvent::TranslationSwitch { code },
                    None => DetectionEvent::TranslationUnavailable { name: cmd.name },
                });
            }
            if !consumed
                && self.settings.follow_reading
                && !names_other_book(self.reading.book())
                && let Some(ev) = self.reading.follow(t.utterance, &t.text, true, &env)
            {
                events.push(DetectionEvent::Reading(ev));
            }
            self.finalized.push_back(t.utterance);
            if self.finalized.len() > 32 {
                self.finalized.pop_front();
            }
            if self
                .partial_cards
                .as_ref()
                .is_some_and(|(u, _)| *u == t.utterance)
            {
                self.partial_cards = None;
            }
            self.last_partial = None;
        } else if accepted.is_empty()
            && self.settings.follow_reading
            && !names_other_book(self.reading.book())
            && let Some(ev) = self.reading.follow(t.utterance, &t.text, false, &env)
        {
            events.push(DetectionEvent::Reading(ev));
        }

        // DET-60: paraphrases on finals with no direct reference ≥ 0.90 and no command.
        let paraphrase = (t.is_final
            && !consumed
            && !resolved.hits.iter().any(|h| h.confidence >= 0.90)
            && !t.text.trim().is_empty())
        .then(|| ParaphraseJob {
            session: self.session,
            run: self.run,
            utterance: t.utterance,
            text: t.text.clone(),
            primary: primary.clone(),
            exclude: resolved
                .hits
                .iter()
                .flat_map(|h| h.passage.verses())
                .chain(
                    self.ctx
                        .history
                        .iter()
                        .flat_map(|p| p.verses().collect::<Vec<_>>()),
                )
                .collect(),
            reading: self.reading.position().map(|r| (r.book, r.chapter)),
            limit: self.settings.paraphrase_limit,
        });

        let (session, run) = (self.session, self.run);
        Output {
            events: events
                .into_iter()
                .map(|event| Emitted {
                    session,
                    run,
                    utterance: Some(t.utterance),
                    from_partial: !t.is_final,
                    event,
                })
                .collect(),
            paraphrase,
        }
    }
}

/// Is this card's cause a reading advance from Follow the reading?
pub fn is_follow(ev: &DetectionEvent) -> bool {
    matches!(
        ev,
        DetectionEvent::Reading(ReadingEvent::Advance {
            cause: AdvanceCause::Follow,
            ..
        })
    )
}
