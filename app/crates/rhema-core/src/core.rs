//! `Core`: the one source of truth for Live, Preview, Queue, Auto, Follow and on-air state, and
//! `Core::apply`, the pure reducer that changes it (ARCH §3–4, CTL §1).
//!
//! `apply` does no I/O, reads no clock and takes no locks. Verse text comes from a
//! [`VerseLookup`] (an in-memory read of the resident translations), so a Present commits inside
//! `apply` and cannot race. Everything the outside world must do is returned as [`Effect`]s.

use std::sync::Arc;

use crate::canon;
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
}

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
        }
    }
}

/// Everything that can change `Core`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Action { action: Action, source: Source },
    /// A detection or reading advance, produced under `session` while Live was at `seen`.
    Detected { passage: Passage, kind: AutoKind, session: SessionRev, seen: PresentRev },
    /// The operator confirmed a `NeedsConfirm` question.
    Confirmed(Action),
    /// Facts about outputs the reducer needs for preconditions (pushed by the output service).
    OutputsAvailable(bool),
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
    pub auto: bool,
    /// Starts off every launch (ARCH §4).
    pub follow: bool,
    pub session: SessionRev,
    pub outputs_available: bool,
    next_id: u64,
}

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
            auto: false,
            follow: false,
            session: SessionRev(0),
            outputs_available: false,
            next_id: 1,
        }
    }

    /// The passage on screen, if any.
    pub fn live_passage(&self) -> Option<Passage> {
        match &self.live.content {
            LiveContent::Scripture { passage, .. } => Some(*passage),
            LiveContent::Cleared(_) => None,
        }
    }

    pub fn program(&self) -> Arc<ProgramState> {
        Arc::new(ProgramState { live: self.live.clone(), on_air: self.on_air, black: self.black })
    }

    pub fn apply(&mut self, input: Input, bible: &dyn VerseLookup) -> (Outcome, Vec<Effect>) {
        let before = (self.live.clone(), self.on_air, self.black);
        let outcome = match input {
            Input::Action { action, source } => self.action(action, source, bible, false),
            Input::Confirmed(action) => self.action(action, Source::Operator(OperatorVia::Ui), bible, true),
            Input::Detected { passage, kind, session, seen } => self.detected(passage, kind, session, seen, bible),
            Input::OutputsAvailable(v) => {
                self.outputs_available = v;
                Outcome::Applied
            }
        };
        let changed = before != (self.live.clone(), self.on_air, self.black);
        let effects = if changed { vec![Effect::Render(self.program())] } else { Vec::new() };
        (outcome, effects)
    }

    fn action(&mut self, action: Action, source: Source, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        use Action::*;
        let op = source.is_operator();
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
                Outcome::Applied
            }
            ClearModeSet(m) => {
                self.clear_mode = m;
                Outcome::Applied
            }
            PreviewSet(p) => self.set_preview(p, bible),
            PreviewNext | PreviewPrev => {
                let Some(p) = self.preview else { return Outcome::NoOp("nothing in Preview") };
                let step = if action == PreviewNext { self.step_after(p.last(), bible) } else { self.step_before(p.first(), bible) };
                match step {
                    Some(r) => {
                        self.preview = Some(Passage::verse(r));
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
                    self.queue_active = None;
                }
                Outcome::Applied
            }
            QueueClear if self.queue.is_empty() => Outcome::NoOp("queue is empty"),
            QueueClear => {
                self.queue.clear();
                self.queue_active = None;
                Outcome::Applied
            }
            AutoSet(v) => {
                self.auto = v;
                Outcome::Applied
            }
            AutoToggle => {
                self.auto = !self.auto;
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
                // Re-resolve Live in the new translation without moving Preview.
                if let Some(p) = self.live_passage() {
                    let by_op = self.live.by_operator;
                    if let Some(content) = self.resolve(p, bible) {
                        self.commit(content, by_op);
                    }
                }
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
                if let Some(p) = self.live_passage() {
                    let by_op = self.live.by_operator;
                    if let Some(content) = self.resolve(p, bible) {
                        self.commit(content, by_op);
                    }
                }
                Outcome::Applied
            }
        }
    }

    /// Follow × Auto (ARCH §4) plus operator-intent precedence.
    fn detected(&mut self, passage: Passage, _kind: AutoKind, session: SessionRev, seen: PresentRev, bible: &dyn VerseLookup) -> Outcome {
        if session != self.session {
            return Outcome::NoOp("stale session");
        }
        if self.resolve(passage, bible).is_none() {
            return Outcome::NoOp("no verified text");
        }
        let mut did = false;
        if self.follow {
            self.preview = Some(passage);
            did = true;
        }
        if self.auto {
            // Never override an operator decision made after this detection was produced.
            if self.live.by_operator && self.live.rev > seen {
                return if did { Outcome::Applied } else { Outcome::NoOp("operator acted since") };
            }
            if self.live_passage() != Some(passage) {
                self.present(passage, false, bible);
                did = true;
            }
        }
        if did { Outcome::Applied } else { Outcome::NoOp("Follow and Auto are off") }
    }

    fn set_on_air(&mut self, on: bool, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        if on && !self.outputs_available && !confirmed {
            return Outcome::NeedsConfirm("No visible display or active NDI feed. Go live anyway?");
        }
        self.on_air = on;
        if on {
            // Going on with no explicit Clear and no Live content seeds Live from Preview.
            let explicit_clear = matches!(self.live.content, LiveContent::Cleared(_)) && self.live.rev > PresentRev(0);
            if self.live_passage().is_none() && !explicit_clear
                && let Some(p) = self.preview
                    && let Some(c) = self.resolve(p, bible) {
                        self.commit(c, true);
                    }
        } else {
            self.live.rev = PresentRev(self.live.rev.0 + 1);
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
        let verses = p
            .verses()
            .map(|v| {
                let primary = bible.text(&self.primary, v)?;
                let secondary = self.secondary.as_ref().and_then(|c| bible.text(c, v));
                Some(LiveVerse { verse: v, primary, secondary })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(LiveContent::Scripture { passage: p, primary: self.primary.clone(), secondary: self.secondary.clone(), verses })
    }

    /// The verse after `r`, crossing chapters, stopping at the end of the book.
    fn step_after(&self, r: PassageRef, bible: &dyn VerseLookup) -> Option<PassageRef> {
        let max = bible.max_verse(r.book, r.chapter)?;
        if r.verse < max {
            return PassageRef::new(r.book, r.chapter, r.verse + 1);
        }
        let chapters = canon::book(r.book)?.chapters;
        (r.chapter < chapters).then(|| PassageRef::new(r.book, r.chapter + 1, 1)).flatten()
    }

    /// The verse before `r`, crossing chapters, stopping at the start of the book.
    fn step_before(&self, r: PassageRef, bible: &dyn VerseLookup) -> Option<PassageRef> {
        if r.verse > 1 {
            return PassageRef::new(r.book, r.chapter, r.verse - 1);
        }
        if r.chapter == 1 {
            return None;
        }
        let max = bible.max_verse(r.book, r.chapter - 1)?;
        PassageRef::new(r.book, r.chapter - 1, max)
    }

    fn queue_add(&mut self, p: Passage, origin: QueueOrigin) -> Outcome {
        if self.queue.iter().any(|q| q.passage.same_as(&p)) {
            return Outcome::NoOp("already in the queue");
        }
        let id = self.next_id;
        self.next_id += 1;
        self.queue.push(QueueItem { id, passage: p, origin });
        Outcome::Applied
    }

    /// Start point: active row, else the row matching Live, else before the first row (CTL §1).
    fn queue_step(&mut self, forward: bool, op: bool, bible: &dyn VerseLookup) -> Outcome {
        if self.queue.is_empty() {
            return Outcome::NoOp("queue is empty");
        }
        let live = self.live_passage();
        let current = self
            .queue_active
            .and_then(|id| self.queue.iter().position(|q| q.id == id))
            .or_else(|| live.and_then(|l| self.queue.iter().position(|q| q.passage.same_as(&l))));
        let next = match (current, forward) {
            (None, true) => Some(0),
            (None, false) => None,
            (Some(i), true) => (i + 1 < self.queue.len()).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        let Some(i) = next else { return Outcome::NoOp(if forward { "end of queue" } else { "start of queue" }) };
        let item = self.queue[i].clone();
        self.queue_active = Some(item.id);
        self.present(item.passage, op, bible)
    }
}
