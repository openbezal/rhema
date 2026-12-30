//! `Core`: the one source of truth for Live, Preview, Queue, Auto, Follow and on-air state, and
//! `Core::apply`, the pure reducer that changes it (ARCH §3–4, CTL §1).
//!
//! `apply` does no I/O, reads no clock and takes no locks. Verse text comes from a
//! [`VerseLookup`] (an in-memory read of the resident translations), so a Present commits inside
//! `apply` and cannot race. Everything the outside world must do is returned as [`Effect`]s.

use std::sync::Arc;

use crate::canon;
use crate::feeds::{CardIn, Feeds, Millis, RunId, Segment};
use crate::ident::{Passage, PassageRef, TranslationCode};

/// Read-only verse access, implemented by `rhema-bible::VerseStore`.
pub trait VerseLookup {
    /// Verse text in `code`, or `None` if the translation lacks it (never another translation's text).
    fn text(&self, code: &TranslationCode, verse: PassageRef) -> Option<Arc<str>>;
    /// Highest verse number in a chapter across bundled translations (DATA-18).
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16>;
    /// Whether `code` is installed.
    fn has_translation(&self, code: &TranslationCode) -> bool;
}

/// Bumped by every Present, Clear, off-air transition and translation change (ARCH §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PresentRev(pub u64);

/// Bumped by New session; events from an older session are dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionRev(pub u64);

/// What an automatic input had seen when it was produced: the app stamps it when it hands a
/// transcript to the detector, the detector echoes it back, and `apply` refuses to let the
/// input override anything the operator changed since (ARCH §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub live: PresentRev,
    /// Bumped by every operator change to Preview.
    pub preview: u64,
    /// Bumped by every Auto on/off change, so re-arming waits for a new candidate.
    pub auto: u64,
}

/// Who asked. Automatic input is gated by Auto/Follow; operator input is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Operator(OperatorVia),
    Automatic(AutoKind),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorVia { Ui, Keyboard, Palette, Remote }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoKind { Detection, Reading, Voice }

impl Source {
    pub fn is_operator(self) -> bool {
        matches!(self, Source::Operator(_))
    }
}

/// How an explicit Clear looks on the outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClearMode {
    /// Keyed outputs go transparent; opaque outputs show the theme background.
    #[default]
    Transparent,
    Black,
    Background,
}

/// One resolved verse on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveVerse {
    pub verse: PassageRef,
    pub primary: Arc<str>,
    /// Secondary-language text, if a secondary translation is set and has this verse.
    pub secondary: Option<Arc<str>>,
}

/// What the screen shows. Immutable; replaced only by the Present and Clear paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveContent {
    Scripture {
        passage: Passage,
        primary: TranslationCode,
        secondary: Option<TranslationCode>,
        verses: Vec<LiveVerse>,
    },
    Cleared(ClearMode),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    pub rev: PresentRev,
    pub content: LiveContent,
    /// Whether the last change came from the operator (automatic input may not override it).
    pub by_operator: bool,
}

/// Where a queue row came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueOrigin { Manual, Direct, Paraphrase }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueItem {
    pub id: u64,
    pub passage: Passage,
    pub origin: QueueOrigin,
    pub added_at: Millis,
}

/// Something on the desk a click can present (CTL `present.item`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemRef {
    Card(u64),
    Queue(u64),
}

/// The go-live question when nothing is connected (UI-29).
pub const CONFIRM_GO_LIVE: &str = "Nothing is connected to show this. Go live anyway?";

/// Operator and remote commands (CTL §1). Ids are listed in [`Action::id`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    LiveToggle,
    LiveSet(bool),
    Black,
    Clear,
    ClearModeSet(ClearMode),
    /// Stage a passage in Preview (a click on a card).
    PreviewSet(Passage),
    PreviewNext,
    PreviewPrev,
    PresentPreview,
    /// Present a specific passage (double-click, number key, remote).
    PresentPassage(Passage),
    VerseNext,
    VersePrev,
    ChapterNext,
    ChapterPrev,
    QueueAdd,
    QueueNext,
    QueuePrev,
    QueueRemove(u64),
    QueueClear,
    AutoSet(bool),
    AutoToggle,
    FollowSet(bool),
    FollowToggle,
    TranslationSet(TranslationCode),
    SecondarySet(Option<TranslationCode>),
    /// Master program opacity in thousandths, clamped to 0–1000.
    OutputFade(u16),
    /// Present the n-th Direct reference / Paraphrase, 1-based as numbered on screen.
    PresentDetection(u8),
    PresentParaphrase(u8),
    PresentItem(ItemRef),
    /// Queue a specific passage (a card's Queue button). Never presents.
    QueueAddPassage(Passage, QueueOrigin),
    DetectionsClear,
    DetectionsUndoClear,
    DetectionsDismiss(u64),
    SuggestionsApply,
    /// The Paraphrases list is being looked at (UI-60); unfreezing applies pending updates.
    ParaphrasesFreeze(bool),
    ListenToggle,
    /// Main output theme by name, matched case-insensitively.
    ThemeSet(String),
    /// Automatic-present confidence threshold in thousandths, clamped to 500–1000.
    DetectThreshold(u16),
    ReadingStop,
    SessionNew,
}

impl Action {
    /// Stable snake_case id used in logs, keymap, palette and remote (CTL §1).
    pub fn id(&self) -> &'static str {
        use Action::*;
        match self {
            LiveToggle => "live.toggle", LiveSet(_) => "live.set", Black => "output.black",
            Clear => "output.clear", ClearModeSet(_) => "output.clear_mode",
            PreviewSet(_) => "present.item", PreviewNext => "preview.next", PreviewPrev => "preview.prev",
            PresentPreview => "present.preview", PresentPassage(_) => "present.item",
            VerseNext => "verse.next", VersePrev => "verse.prev",
            ChapterNext => "chapter.next", ChapterPrev => "chapter.prev",
            QueueAdd => "queue.add", QueueNext => "queue.next", QueuePrev => "queue.prev",
            QueueRemove(_) => "queue.remove", QueueClear => "queue.clear",
            AutoSet(_) => "auto.set", AutoToggle => "auto.toggle",
            FollowSet(_) => "follow.set", FollowToggle => "follow.toggle",
            TranslationSet(_) => "translation.set", SecondarySet(_) => "translation.secondary",
            OutputFade(_) => "output.fade", PresentDetection(_) => "present.detection",
            PresentParaphrase(_) => "present.paraphrase", PresentItem(_) => "present.item",
            QueueAddPassage(..) => "queue.add", DetectionsClear => "detections.clear",
            DetectionsUndoClear => "detections.undo_clear", DetectionsDismiss(_) => "detections.dismiss",
            SuggestionsApply => "suggestions.apply", ParaphrasesFreeze(_) => "suggestions.freeze",
            ListenToggle => "listen.toggle", ThemeSet(_) => "theme.set",
            DetectThreshold(_) => "detect.threshold", ReadingStop => "reading.stop", SessionNew => "session.new",
        }
    }
}

/// Everything that can change `Core`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Action { action: Action, source: Source },
    /// A detection or reading advance, produced under `session` while Live was at `seen`.
    Detected { passage: Passage, kind: AutoKind, session: SessionRev, seen: Seen },
    /// The operator confirmed a `NeedsConfirm` question.
    Confirmed(Action),
    /// Facts about outputs the reducer needs for preconditions (pushed by the output service).
    OutputsAvailable(bool),
    /// A direct reference card (shown even when Auto is off).
    DirectCard { card: CardIn, session: SessionRev },
    /// A card first shown on a partial that the final did not confirm.
    DirectWithdrawn { passage: Passage, session: SessionRev },
    /// One paraphrase search batch, by relevance.
    Paraphrases { batch: Vec<CardIn>, session: SessionRev },
    Transcript { segment: Segment, is_final: bool, session: SessionRev, run: RunId },
    /// Transcription confirmed live under `run` / ended.
    RunStarted(RunId),
    RunEnded(RunId),
    /// Why Listen cannot start (no input device, no key), or `None` when it can.
    ListenBlocked(Option<String>),
    /// Installed theme names, for `theme.set`.
    ThemesAvailable(Vec<Arc<str>>),
    ReadingActive(bool),
}

/// What `apply` decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    NoOp(&'static str),
    Rejected(String),
    NeedsConfirm(&'static str),
}

/// Work for the effect runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Compose and send a new program frame from this Live state.
    Render(Arc<ProgramState>),
    /// Master program opacity in thousandths.
    Fade(u16),
    MainTheme(Arc<str>),
    DetectThreshold(u16),
    /// Start (true) or stop transcription.
    Listen(bool),
    ReadingStop,
    /// Tell the detector and journal a new session began; drop older context.
    SessionReset(SessionRev),
    /// Persist a new final transcript segment (ARCH-25).
    Journal { segment: Segment, session: SessionRev },
    /// A message for the operator about an action that was applied with a caveat.
    Notice(String),
}

/// The program snapshot handed to the compositor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramState {
    pub live: Live,
    pub on_air: bool,
    pub black: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    pub primary: TranslationCode,
    pub secondary: Option<TranslationCode>,
    pub preview: Option<Passage>,
    pub live: Live,
    pub on_air: bool,
    pub black: bool,
    pub clear_mode: ClearMode,
    pub queue: Vec<QueueItem>,
    pub queue_active: Option<u64>,
    /// The active row was the first and got removed: the next step starts at row 0 regardless of Live.
    queue_start: bool,
    pub auto: bool,
    /// Starts off every launch (ARCH §4).
    pub follow: bool,
    pub session: SessionRev,
    pub outputs_available: bool,
    pub feeds: Feeds,
    /// Thousandths; 1000 = fully visible.
    pub fade: u16,
    pub main_theme: Option<Arc<str>>,
    pub themes: Vec<Arc<str>>,
    /// Thousandths, 500–1000.
    pub detect_threshold: u16,
    /// Current transcription run, set once the provider confirms it.
    pub run: Option<RunId>,
    /// Listening was asked for (desired state; `run` is the observed one).
    pub listening: bool,
    pub listen_blocked: Option<String>,
    pub reading: bool,
    /// Time of the last `apply_at`.
    pub now: Millis,
    /// See [`Seen`].
    pub preview_rev: u64,
    pub auto_epoch: u64,
    /// Live holds an explicit operator Clear (not the empty start state).
    pub explicit_clear: bool,
    next_id: u64,
    effects: Vec<Effect>,
}

/// Default automatic-present threshold (DET-72).
pub const DEFAULT_THRESHOLD: u16 = 850;

impl Core {
    pub fn new(primary: TranslationCode) -> Self {
        Self {
            primary,
            secondary: None,
            preview: None,
            live: Live { rev: PresentRev(0), content: LiveContent::Cleared(ClearMode::default()), by_operator: true },
            on_air: false,
            black: false,
            clear_mode: ClearMode::default(),
            queue: Vec::new(),
            queue_active: None,
            queue_start: false,
            auto: false,
            follow: false,
            session: SessionRev(0),
            outputs_available: false,
            feeds: Feeds::default(),
            fade: 1000,
            main_theme: None,
            themes: Vec::new(),
            detect_threshold: DEFAULT_THRESHOLD,
            run: None,
            listening: false,
            listen_blocked: None,
            reading: false,
            now: Millis(0),
            preview_rev: 0,
            auto_epoch: 0,
            explicit_clear: false,
            next_id: 1,
            effects: Vec::new(),
        }
    }

    /// The passage on screen, if any.
    pub fn live_passage(&self) -> Option<Passage> {
        match &self.live.content {
            LiveContent::Scripture { passage, .. } => Some(*passage),
            LiveContent::Cleared(_) => None,
        }
    }

    /// Stamp for automatic work started now.
    pub fn seen(&self) -> Seen {
        Seen { live: self.live.rev, preview: self.preview_rev, auto: self.auto_epoch }
    }

    pub fn program(&self) -> Arc<ProgramState> {
        Arc::new(ProgramState { live: self.live.clone(), on_air: self.on_air, black: self.black })
    }

    /// `apply_at` at the time of the previous call.
    pub fn apply(&mut self, input: Input, bible: &dyn VerseLookup) -> (Outcome, Vec<Effect>) {
        self.apply_at(input, self.now, bible)
    }

    /// The reducer. `now` is monotonic and never goes backwards here.
    pub fn apply_at(&mut self, input: Input, now: Millis, bible: &dyn VerseLookup) -> (Outcome, Vec<Effect>) {
        self.now = self.now.max(now);
        self.feeds.expire(self.now);
        let before = (self.live.clone(), self.on_air, self.black);
        let outcome = match input {
            Input::Action { action, source } => self.action(action, source, bible, false),
            Input::Confirmed(action) => {
                // The question was "go live?": confirming never turns on-air off.
                let action = if action == Action::LiveToggle { Action::LiveSet(true) } else { action };
                if action == Action::LiveSet(true) && self.on_air {
                    Outcome::NoOp("already set")
                } else {
                    self.action(action, Source::Operator(OperatorVia::Ui), bible, true)
                }
            }
            Input::Detected { passage, kind, session, seen } => self.detected(passage, kind, session, seen, bible),
            Input::OutputsAvailable(v) => {
                self.outputs_available = v;
                Outcome::Applied
            }
            Input::DirectCard { card, session } => {
                if session != self.session {
                    return (Outcome::NoOp("stale session"), Vec::new());
                }
                if self.resolve(card.passage, bible).is_none() {
                    Outcome::NoOp("no verified text")
                } else if self.feeds.add_direct(card, self.now) {
                    Outcome::Applied
                } else {
                    Outcome::NoOp("dismissed recently")
                }
            }
            Input::DirectWithdrawn { passage, session } => {
                if session != self.session {
                    Outcome::NoOp("stale session")
                } else if self.feeds.withdraw(&passage) {
                    Outcome::Applied
                } else {
                    Outcome::NoOp("nothing to withdraw")
                }
            }
            Input::Paraphrases { batch, session } => {
                if session != self.session {
                    Outcome::NoOp("stale session")
                } else {
                    let batch = batch.into_iter().filter(|c| self.resolve(c.passage, bible).is_some()).collect();
                    self.feeds.add_paraphrases(batch, self.now);
                    Outcome::Applied
                }
            }
            Input::Transcript { segment, is_final, session, run } => {
                if session != self.session || self.run != Some(run) {
                    Outcome::NoOp("stale run")
                } else {
                    if let Some(seg) = self.feeds.transcript(segment, is_final) {
                        self.effects.push(Effect::Journal { segment: seg, session });
                    }
                    Outcome::Applied
                }
            }
            Input::RunStarted(run) => {
                self.run = Some(run);
                self.listening = true;
                Outcome::Applied
            }
            Input::RunEnded(run) => {
                if self.run == Some(run) {
                    self.run = None;
                    self.listening = false;
                    self.feeds.transcript.partial = None;
                    Outcome::Applied
                } else {
                    Outcome::NoOp("stale run")
                }
            }
            Input::ListenBlocked(b) => {
                self.listen_blocked = b;
                Outcome::Applied
            }
            Input::ThemesAvailable(t) => {
                self.themes = t;
                Outcome::Applied
            }
            Input::ReadingActive(v) => {
                self.reading = v;
                Outcome::Applied
            }
        };
        if let Some(p) = self.live_passage()
            && before.0.rev != self.live.rev
        {
            self.feeds.mark_presented(&p);
        }
        let mut effects = std::mem::take(&mut self.effects);
        if before != (self.live.clone(), self.on_air, self.black) {
            effects.insert(0, Effect::Render(self.program()));
        }
        (outcome, effects)
    }

    fn action(&mut self, action: Action, source: Source, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        use Action::*;
        let op = source.is_operator();
        if !op {
            // CTL-05: automatic sources may only present (with Auto on) or browse (with Follow on).
            let presents = matches!(action, PresentPassage(_) | VerseNext | VersePrev | ChapterNext | ChapterPrev);
            let browses = matches!(action, PreviewSet(_) | PreviewNext | PreviewPrev);
            let allowed = (presents && self.auto) || (browses && self.follow) || matches!(action, TranslationSet(_));
            if !allowed {
                return Outcome::NoOp("automatic input is off for this");
            }
            if presents && self.live.by_operator && self.explicit_clear {
                return Outcome::NoOp("operator cleared the screen");
            }
        }
        match action {
            LiveToggle => self.set_on_air(!self.on_air, bible, confirmed),
            LiveSet(v) if v == self.on_air => Outcome::NoOp("already set"),
            LiveSet(v) => self.set_on_air(v, bible, confirmed),
            Black => {
                self.black = !self.black;
                Outcome::Applied
            }
            Clear => {
                if matches!(self.live.content, LiveContent::Cleared(m) if m == self.clear_mode) {
                    return Outcome::NoOp("already cleared");
                }
                self.commit(LiveContent::Cleared(self.clear_mode), op);
                self.explicit_clear = true;
                Outcome::Applied
            }
            ClearModeSet(m) => {
                self.clear_mode = m;
                Outcome::Applied
            }
            PreviewSet(p) => {
                let out = self.set_preview(p, bible);
                if op && out == Outcome::Applied {
                    self.preview_rev += 1;
                }
                out
            }
            PreviewNext | PreviewPrev => {
                let Some(p) = self.preview else { return Outcome::NoOp("nothing in Preview") };
                let step = if action == PreviewNext { self.step_after(p.last(), bible) } else { self.step_before(p.first(), bible) };
                match step {
                    Some(r) => {
                        self.preview = Some(Passage::verse(r));
                        if op {
                            self.preview_rev += 1;
                        }
                        Outcome::Applied
                    }
                    None => Outcome::NoOp(if action == PreviewNext { "End of book" } else { "Start of book" }),
                }
            }
            PresentPreview => match self.preview {
                Some(p) => self.present(p, op, bible),
                None => Outcome::NoOp("nothing in Preview"),
            },
            PresentPassage(p) => self.present(p, op, bible),
            VerseNext | VersePrev => {
                let from = self.live_passage().or(self.preview);
                let Some(p) = from else { return Outcome::NoOp("nothing to step from") };
                let step = if action == VerseNext { self.step_after(p.last(), bible) } else { self.step_before(p.first(), bible) };
                match step {
                    Some(r) => self.present(Passage::verse(r), op, bible),
                    None => Outcome::NoOp(if action == VerseNext { "End of book" } else { "Start of book" }),
                }
            }
            ChapterNext | ChapterPrev => {
                let Some(p) = self.live_passage().or(self.preview) else { return Outcome::NoOp("nothing to step from") };
                let ch = if action == ChapterNext { p.chapter.checked_add(1) } else { p.chapter.checked_sub(1) };
                match ch.and_then(|c| PassageRef::new(p.book, c, 1)) {
                    Some(r) => self.present(Passage::verse(r), op, bible),
                    None => Outcome::NoOp("no such chapter"),
                }
            }
            QueueAdd => {
                let Some(p) = self.preview else { return Outcome::NoOp("nothing in Preview") };
                self.queue_add(p, QueueOrigin::Manual)
            }
            QueueNext | QueuePrev => self.queue_step(action == QueueNext, op, bible),
            QueueRemove(id) => {
                let Some(i) = self.queue.iter().position(|q| q.id == id) else { return Outcome::NoOp("no such row") };
                self.queue.remove(i);
                if self.queue_active == Some(id) {
                    // Stay in place: the next step goes to the row after the removed one.
                    self.queue_active = i.checked_sub(1).and_then(|j| self.queue.get(j)).map(|q| q.id);
                    if self.queue_active.is_none() {
                        self.queue_start = true;
                    }
                }
                Outcome::Applied
            }
            QueueClear if self.queue.is_empty() => Outcome::NoOp("queue is empty"),
            QueueClear => {
                self.queue.clear();
                self.queue_active = None;
                self.queue_start = false;
                Outcome::Applied
            }
            AutoSet(v) => {
                if self.auto != v {
                    self.auto = v;
                    self.auto_epoch += 1;
                }
                Outcome::Applied
            }
            AutoToggle => {
                self.auto = !self.auto;
                self.auto_epoch += 1;
                Outcome::Applied
            }
            FollowSet(v) => {
                self.follow = v;
                Outcome::Applied
            }
            FollowToggle => {
                self.follow = !self.follow;
                Outcome::Applied
            }
            TranslationSet(code) => {
                if !bible.has_translation(&code) {
                    return Outcome::Rejected(format!("{code} is not installed"));
                }
                if self.secondary.as_ref() == Some(&code) {
                    self.secondary = None;
                }
                self.primary = code;
                self.rerender_live(bible);
                Outcome::Applied
            }
            SecondarySet(code) => {
                if let Some(c) = &code {
                    if !bible.has_translation(c) {
                        return Outcome::Rejected(format!("{c} is not installed"));
                    }
                    if *c == self.primary {
                        return Outcome::Rejected("secondary must differ from primary".into());
                    }
                }
                self.secondary = code;
                self.rerender_live(bible);
                Outcome::Applied
            }
            OutputFade(v) => {
                let v = v.min(1000);
                if v == self.fade {
                    return Outcome::NoOp("already set");
                }
                self.fade = v;
                self.effects.push(Effect::Fade(v));
                Outcome::Applied
            }
            PresentDetection(n) | PresentParaphrase(n) => {
                let list = if matches!(action, PresentDetection(_)) { &self.feeds.direct } else { &self.feeds.paraphrases };
                match (n as usize).checked_sub(1).and_then(|i| list.get(i)) {
                    Some(c) => self.present(c.passage, op, bible),
                    None => Outcome::NoOp("no such item"),
                }
            }
            PresentItem(ItemRef::Card(id)) => match self.feeds.card(id) {
                Some(c) => self.present(c.passage, op, bible),
                None => Outcome::NoOp("no such item"),
            },
            PresentItem(ItemRef::Queue(id)) => match self.queue.iter().find(|q| q.id == id) {
                Some(q) => {
                    let p = q.passage;
                    let out = self.present(p, op, bible);
                    if out == Outcome::Applied {
                        self.queue_active = Some(id);
                    }
                    out
                }
                None => Outcome::NoOp("no such row"),
            },
            QueueAddPassage(p, origin) => {
                if self.resolve(p, bible).is_none() {
                    return Outcome::Rejected(format!("{p} is not in {}", self.primary));
                }
                self.queue_add(p, origin)
            }
            DetectionsClear => {
                if self.feeds.clear(self.now) { Outcome::Applied } else { Outcome::NoOp("lists are empty") }
            }
            DetectionsUndoClear => {
                if self.feeds.undo_clear(self.now) { Outcome::Applied } else { Outcome::NoOp("nothing to restore") }
            }
            DetectionsDismiss(id) => {
                if self.feeds.dismiss(id, self.now) { Outcome::Applied } else { Outcome::NoOp("no such item") }
            }
            SuggestionsApply => {
                if self.feeds.apply_pending(self.now) { Outcome::Applied } else { Outcome::NoOp("no updates") }
            }
            ParaphrasesFreeze(v) => {
                if self.feeds.paraphrases_frozen == v {
                    return Outcome::NoOp("already set");
                }
                self.feeds.paraphrases_frozen = v;
                if !v {
                    self.feeds.apply_pending(self.now);
                    self.feeds.expire(self.now);
                }
                Outcome::Applied
            }
            ListenToggle => {
                if !self.listening
                    && let Some(why) = &self.listen_blocked {
                        return Outcome::Rejected(why.clone());
                    }
                self.listening = !self.listening;
                self.effects.push(Effect::Listen(self.listening));
                Outcome::Applied
            }
            ThemeSet(name) => {
                let Some(t) = self.themes.iter().find(|t| t.eq_ignore_ascii_case(name.trim())).cloned() else {
                    return Outcome::Rejected(format!("No theme called {name:?}"));
                };
                self.main_theme = Some(t.clone());
                self.effects.push(Effect::MainTheme(t));
                Outcome::Applied
            }
            DetectThreshold(v) => {
                let v = v.clamp(500, 1000);
                self.detect_threshold = v;
                self.effects.push(Effect::DetectThreshold(v));
                Outcome::Applied
            }
            ReadingStop => {
                if !self.reading {
                    return Outcome::NoOp("not following a reading");
                }
                self.reading = false;
                self.effects.push(Effect::ReadingStop);
                Outcome::Applied
            }
            SessionNew => {
                if self.listening || self.run.is_some() {
                    return Outcome::Rejected("Stop listening before starting a new session".into());
                }
                if self.on_air {
                    return Outcome::Rejected("Go off air before starting a new session".into());
                }
                self.session = SessionRev(self.session.0 + 1);
                self.feeds.reset();
                self.reading = false;
                self.effects.push(Effect::SessionReset(self.session));
                Outcome::Applied
            }
        }
    }

    /// Follow × Auto (ARCH §4) plus operator-intent precedence.
    fn detected(&mut self, passage: Passage, _kind: AutoKind, session: SessionRev, seen: Seen, bible: &dyn VerseLookup) -> Outcome {
        if session != self.session {
            return Outcome::NoOp("stale session");
        }
        if self.resolve(passage, bible).is_none() {
            return Outcome::NoOp("no verified text");
        }
        let mut did = false;
        // Never move a Preview the operator chose after this detection was produced.
        if self.follow && self.preview_rev <= seen.preview {
            self.preview = Some(passage);
            did = true;
        }
        if self.auto {
            // Auto re-armed after this was produced: wait for a new candidate.
            if seen.auto != self.auto_epoch {
                return if did { Outcome::Applied } else { Outcome::NoOp("Auto changed since") };
            }
            // Never override an operator decision made after this detection was produced.
            if self.live.by_operator && self.live.rev > seen.live {
                return if did { Outcome::Applied } else { Outcome::NoOp("operator acted since") };
            }
            if self.live_passage() != Some(passage) {
                self.present(passage, false, bible);
                did = true;
            }
        }
        if did { Outcome::Applied } else { Outcome::NoOp("Follow and Auto are off") }
    }

    /// Re-resolve Live after a translation change (bumps the rev either way). If the Live verse
    /// is missing in the new primary, the screen keeps the old text and the operator is told.
    fn rerender_live(&mut self, bible: &dyn VerseLookup) {
        let by_op = self.live.by_operator;
        match self.live_passage() {
            Some(p) => match self.resolve(p, bible) {
                Some(content) => self.commit(content, by_op),
                None => {
                    self.live.rev = PresentRev(self.live.rev.0 + 1);
                    self.effects.push(Effect::Notice(format!(
                        "{p} is not in {}: the screen keeps the previous translation",
                        self.primary
                    )));
                }
            },
            None => self.live.rev = PresentRev(self.live.rev.0 + 1),
        }
    }

    fn set_on_air(&mut self, on: bool, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        if on && !self.outputs_available && !confirmed {
            return Outcome::NeedsConfirm(CONFIRM_GO_LIVE);
        }
        self.on_air = on;
        if on {
            // Going on with no explicit Clear and no Live content seeds Live from Preview.
            if self.live_passage().is_none() && !self.explicit_clear
                && let Some(p) = self.preview
                    && let Some(c) = self.resolve(p, bible) {
                        self.commit(c, true);
                    }
        } else {
            // Hiding the screen is an operator decision a stale detection must not undo.
            self.live.rev = PresentRev(self.live.rev.0 + 1);
            self.live.by_operator = true;
        }
        Outcome::Applied
    }

    fn set_preview(&mut self, p: Passage, bible: &dyn VerseLookup) -> Outcome {
        if self.resolve(p, bible).is_none() {
            return Outcome::Rejected(format!("{p} is not in {}", self.primary));
        }
        self.preview = Some(p);
        Outcome::Applied
    }

    fn present(&mut self, p: Passage, by_operator: bool, bible: &dyn VerseLookup) -> Outcome {
        match self.resolve(p, bible) {
            Some(content) => {
                self.commit(content, by_operator);
                self.explicit_clear = false;
                if by_operator {
                    // UI-13: what the operator puts on screen is also staged in Preview.
                    self.preview = Some(p);
                    self.preview_rev += 1;
                }
                Outcome::Applied
            }
            None => Outcome::Rejected(format!("{p} is not in {}", self.primary)),
        }
    }

    fn commit(&mut self, content: LiveContent, by_operator: bool) {
        self.live = Live { rev: PresentRev(self.live.rev.0 + 1), content, by_operator };
    }

    /// Verified text for every verse in the primary; secondary is optional per verse and never
    /// blocks a valid primary (DATA-17).
    fn resolve(&self, p: Passage, bible: &dyn VerseLookup) -> Option<LiveContent> {
        let texts = verified_texts(bible, &self.primary, &p)?;
        let verses = texts
            .into_iter()
            .map(|(v, primary)| {
                let secondary = self.secondary.as_ref().and_then(|c| bible.text(c, v)).filter(|t| !t.is_empty());
                LiveVerse { verse: v, primary, secondary }
            })
            .collect();
        Some(LiveContent::Scripture { passage: p, primary: self.primary.clone(), secondary: self.secondary.clone(), verses })
    }

    /// The verse after `r`, crossing chapters, stopping at the end of the book.
    /// Skips verses the primary omits; a chapter ends at its last verse in the primary.
    fn step_after(&self, r: PassageRef, bible: &dyn VerseLookup) -> Option<PassageRef> {
        let has = |v: PassageRef| bible.text(&self.primary, v).is_some_and(|t| !t.is_empty());
        let max = bible.max_verse(r.book, r.chapter).unwrap_or(0);
        if let Some(v) = (r.verse.saturating_add(1)..=max).filter_map(|v| PassageRef::new(r.book, r.chapter, v)).find(|&v| has(v)) {
            return Some(v);
        }
        let chapters = canon::book(r.book)?.chapters;
        let ch = r.chapter.checked_add(1).filter(|&c| c <= chapters)?;
        let max = bible.max_verse(r.book, ch)?;
        (1..=max).filter_map(|v| PassageRef::new(r.book, ch, v)).find(|&v| has(v))
    }

    /// The verse before `r`, crossing chapters, stopping at the start of the book.
    fn step_before(&self, r: PassageRef, bible: &dyn VerseLookup) -> Option<PassageRef> {
        let has = |v: PassageRef| bible.text(&self.primary, v).is_some_and(|t| !t.is_empty());
        if let Some(v) = (1..r.verse).rev().filter_map(|v| PassageRef::new(r.book, r.chapter, v)).find(|&v| has(v)) {
            return Some(v);
        }
        let ch = r.chapter.checked_sub(1).filter(|&c| c >= 1)?;
        let max = bible.max_verse(r.book, ch)?;
        (1..=max).rev().filter_map(|v| PassageRef::new(r.book, ch, v)).find(|&v| has(v))
    }

    fn queue_add(&mut self, p: Passage, origin: QueueOrigin) -> Outcome {
        if self.queue.iter().any(|q| q.passage.same_as(&p)) {
            return Outcome::NoOp("already in the queue");
        }
        let id = self.next_id;
        self.next_id += 1;
        self.queue.push(QueueItem { id, passage: p, origin, added_at: self.now });
        Outcome::Applied
    }

    /// Start point: active row, else the row matching Live, else before the first row (CTL §1).
    fn queue_step(&mut self, forward: bool, op: bool, bible: &dyn VerseLookup) -> Outcome {
        if self.queue.is_empty() {
            return Outcome::NoOp("queue is empty");
        }
        let live = self.live_passage();
        let current = if std::mem::take(&mut self.queue_start) {
            None
        } else {
            self.queue_active
                .and_then(|id| self.queue.iter().position(|q| q.id == id))
                .or_else(|| live.and_then(|l| self.queue.iter().position(|q| q.passage.same_as(&l))))
        };
        let next = match (current, forward) {
            (None, true) => Some(0),
            (None, false) => None,
            (Some(i), true) => (i + 1 < self.queue.len()).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        let Some(item) = next.and_then(|i| self.queue.get(i)).cloned() else {
            return Outcome::NoOp(if forward { "end of queue" } else { "start of queue" });
        };
        self.queue_active = Some(item.id);
        self.present(item.passage, op, bible)
    }
}

/// Verified primary text for a passage (DATA-17). A single verse must exist. A range must have
/// its first and last verse; verses the translation omits inside it (empty placeholders such as
/// ESV Matthew 17:21) are skipped. A malformed passage resolves to nothing.
pub fn verified_texts(bible: &dyn VerseLookup, code: &TranslationCode, p: &Passage) -> Option<Vec<(PassageRef, Arc<str>)>> {
    if p.start == 0 || p.end < p.start || PassageRef::new(p.book, p.chapter, p.end).is_none() {
        return None;
    }
    let text = |v: PassageRef| bible.text(code, v).filter(|t| !t.is_empty());
    text(p.first())?;
    text(p.last())?;
    let out: Vec<_> = p.verses().filter_map(|v| text(v).map(|t| (v, t))).collect();
    (!out.is_empty()).then_some(out)
}
