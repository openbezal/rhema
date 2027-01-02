//! `Core`: the one source of truth for Live, Preview, Queue, Auto, Follow and on-air state, and
//! `Core::apply`, the pure reducer that changes it (ARCH §3–4, CTL §1).
//!
//! `apply` does no I/O, reads no clock and takes no locks. Verse text comes from a
//! [`VerseLookup`] (an in-memory read of the resident translations), so a Present commits inside
//! `apply` and cannot race. Everything the outside world must do is returned as [`Effect`]s.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::feeds::{CardKind, Feeds, Millis, RunId};
use crate::ident::{Passage, PassageRef, TranslationCode};
use crate::outputs::Pages;

mod action;
mod present;
mod queue;
mod reduce;
mod resolve;
mod restore;
mod songs;

pub use action::{Action, Effect, Input, Outcome};
pub use resolve::verified_texts;
pub use restore::{Preferences, SavedCard, SavedSession};
pub use songs::{CueKey, Desk, SongCue, SongDesk};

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

/// The books the church renamed, by number. They keep that name in every translation.
pub type BookNames = Arc<BTreeMap<u8, Arc<str>>>;

/// What the screen shows. Immutable; replaced only by the Present and Clear paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveContent {
    Scripture {
        passage: Passage,
        /// What the church calls the book, when it gave it a name of its own.
        book: Option<Arc<str>>,
        primary: TranslationCode,
        secondary: Option<TranslationCode>,
        verses: Vec<LiveVerse>,
    },
    /// One slide of a song or a quick text. Its words may be empty (Blank).
    Song(Arc<SongCue>),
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

/// The program snapshot handed to the compositor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramState {
    pub live: Live,
    pub on_air: bool,
    pub black: bool,
    /// Whose settings the outputs use: those for the Bible or those for songs. After a Clear it
    /// stays what it was, so that only the words go.
    pub desk: Desk,
    /// What the other page put up, for the outputs that show only that (OUT-68).
    pub other: Option<Live>,
}

impl ProgramState {
    /// Whose words an output with these settings shows: the newest it is set for.
    pub fn desk_for(&self, bible: bool, songs: bool) -> Desk {
        turned_to(self.desk, self.other.is_some(), bible, songs)
    }
    /// What `desk` put up.
    pub fn live_of(&self, desk: Desk) -> &Live {
        self.other.as_ref().filter(|_| desk != self.desk).unwrap_or(&self.live)
    }
    /// The verse on screen, or else what was put up last. Only verses have parts.
    pub fn verse(&self) -> &Live {
        self.other.as_ref().filter(|o| o.is_verse()).unwrap_or(&self.live)
    }
}

fn turned_to(front: Desk, has_other: bool, bible: bool, songs: bool) -> Desk {
    let wants = if front == Desk::Bible { bible } else { songs };
    if wants || !has_other { front } else { front.other() }
}

impl Live {
    pub fn is_verse(&self) -> bool {
        matches!(self.content, LiveContent::Scripture { .. })
    }
    pub fn is_song(&self) -> bool {
        matches!(self.content, LiveContent::Song(_))
    }
    pub fn is_cleared(&self) -> bool {
        matches!(self.content, LiveContent::Cleared(_))
    }
}

/// What the outputs that are on are set to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputsShow {
    /// One shows the Bible and no songs.
    pub bible_alone: bool,
    /// One shows songs and not the Bible.
    pub songs_alone: bool,
    /// One shows both, whichever is newer.
    pub both: bool,
}

impl Default for OutputsShow {
    fn default() -> Self {
        Self { bible_alone: false, songs_alone: false, both: true }
    }
}

impl OutputsShow {
    fn alone(self, desk: Desk) -> bool {
        if desk == Desk::Bible { self.bible_alone } else { self.songs_alone }
    }
    /// The Bible and songs each have an output of their own, so each page works by itself.
    pub fn apart(self) -> bool {
        self.bible_alone && self.songs_alone
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    pub primary: TranslationCode,
    pub secondary: Option<TranslationCode>,
    pub preview: Option<Passage>,
    /// What was put up last.
    pub live: Live,
    /// What the other page has up. There is one exactly while an output shows only that page's
    /// words (OUT-68).
    pub other: Option<Live>,
    pub shows: OutputsShow,
    pub on_air: bool,
    pub black: bool,
    pub clear_mode: ClearMode,
    pub book_names: BookNames,
    pub queue: Vec<QueueItem>,
    pub queue_active: Option<u64>,
    /// The active row was the first and got removed: the next step starts at row 0 regardless of Live.
    queue_start: bool,
    pub auto: bool,
    /// Starts off every launch (ARCH §4).
    pub follow: bool,
    pub session: SessionRev,
    pub outputs_available: bool,
    /// Page on screen; read it with [`Core::live_page`].
    pub pages: Pages,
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
    /// Listening was asked for again while the previous run is still finishing.
    restart: bool,
    pub listen_blocked: Option<String>,
    pub reading: bool,
    /// Time of the last `apply_at`.
    pub now: Millis,
    /// See [`Seen`].
    pub preview_rev: u64,
    pub auto_epoch: u64,
    /// The operator cleared the verse, or everything (not the empty start state).
    pub explicit_clear: bool,
    /// What Clear took off the screen, and the part a verse was at; pressing the lit Clear button
    /// brings it back (UI-30).
    verse_before: Option<(Passage, u16)>,
    song_before: Option<Arc<SongCue>>,
    pub songs: SongDesk,
    pub desk: Desk,
    /// What was last on screen: a verse or a song.
    shown: Desk,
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
            other: None,
            shows: OutputsShow::default(),
            on_air: false,
            black: false,
            clear_mode: ClearMode::default(),
            book_names: BookNames::default(),
            queue: Vec::new(),
            queue_active: None,
            queue_start: false,
            auto: false,
            follow: false,
            session: SessionRev(0),
            outputs_available: false,
            pages: Pages::default(),
            feeds: Feeds::default(),
            fade: 1000,
            main_theme: None,
            themes: Vec::new(),
            detect_threshold: DEFAULT_THRESHOLD,
            run: None,
            listening: false,
            restart: false,
            listen_blocked: None,
            reading: false,
            now: Millis(0),
            preview_rev: 0,
            auto_epoch: 0,
            explicit_clear: false,
            verse_before: None,
            song_before: None,
            songs: SongDesk::default(),
            desk: Desk::default(),
            shown: Desk::default(),
            next_id: 1,
            effects: Vec::new(),
        }
    }

    /// The passage on screen, if any.
    pub fn live_passage(&self) -> Option<Passage> {
        match &self.verse()?.content {
            LiveContent::Scripture { passage, .. } => Some(*passage),
            LiveContent::Song(_) | LiveContent::Cleared(_) => None,
        }
    }

    /// Both things that can be on screen, the newest first.
    fn up(&self) -> impl Iterator<Item = &Live> {
        std::iter::once(&self.live).chain(&self.other)
    }
    /// The verse on screen.
    pub fn verse(&self) -> Option<&Live> {
        self.up().find(|l| l.is_verse())
    }
    /// The song on screen.
    pub fn song(&self) -> Option<&Live> {
        self.up().find(|l| l.is_song())
    }
    /// What there is to see: the newest that is not cleared.
    pub fn on_screen(&self) -> &Live {
        self.up().find(|l| !l.is_cleared()).unwrap_or(&self.live)
    }
    /// The revision that parts are counted for.
    pub fn verse_rev(&self) -> PresentRev {
        self.verse().unwrap_or(&self.live).rev
    }
    /// What an output with these settings shows.
    pub fn live_on(&self, bible: bool, songs: bool) -> &Live {
        self.live_of(turned_to(self.shown, self.other.is_some(), bible, songs))
    }
    fn live_of(&self, desk: Desk) -> &Live {
        self.other.as_ref().filter(|_| desk != self.shown).unwrap_or(&self.live)
    }
    fn newest_rev(&self) -> PresentRev {
        self.up().map(|l| l.rev).max().unwrap_or(self.live.rev)
    }
    fn next_rev(&self) -> PresentRev {
        PresentRev(self.newest_rev().0 + 1)
    }

    /// Keeps a place for the other page's words while an output shows only those.
    fn outputs_show(&mut self, shows: OutputsShow) {
        self.shows = shows;
        if !shows.alone(self.shown.other()) {
            self.other = None;
        } else if self.other.is_none() {
            self.other = Some(Live { rev: PresentRev(0), content: LiveContent::Cleared(ClearMode::default()), by_operator: true });
        }
    }

    /// Stamp for automatic work started now.
    pub fn seen(&self) -> Seen {
        Seen { live: self.newest_rev(), preview: self.preview_rev, auto: self.auto_epoch }
    }

    pub fn program(&self) -> Arc<ProgramState> {
        Arc::new(ProgramState { live: self.live.clone(), on_air: self.on_air, black: self.black, desk: self.shown, other: self.other.clone() })
    }

    /// `apply_at` at the time of the previous call.
    pub fn apply(&mut self, input: Input, bible: &dyn VerseLookup) -> (Outcome, Vec<Effect>) {
        self.apply_at(input, self.now, bible)
    }

    /// The reducer. `now` is monotonic and never goes backwards here.
    pub fn apply_at(&mut self, input: Input, now: Millis, bible: &dyn VerseLookup) -> (Outcome, Vec<Effect>) {
        self.now = self.now.max(now);
        self.feeds.expire(self.now);
        self.feeds.note_order(self.now, false);
        let own_change = matches!(
            &input,
            Input::Action {
                action: Action::DetectionsClear(_)
                    | Action::DetectionsUndoClear(_)
                    | Action::DetectionsDismiss(_)
                    | Action::SuggestionsApply
                    | Action::DirectApply,
                source: Source::Operator(_),
            }
        );
        let before = (self.live.clone(), self.other.clone(), self.on_air, self.black);
        let verse_was = self.verse().map(|v| v.rev);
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
            Input::OutputsShow(shows) => {
                self.outputs_show(shows);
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
                    if let Some(seg) = self.feeds.transcript(segment, is_final, self.desk == Desk::Songs) {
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
                    // Stop, then Start before the old run finished: the new start still stands.
                    self.listening = self.listening && self.restart;
                    self.restart = false;
                    self.feeds.transcript.partial = None;
                    self.feeds.sung.partial = None;
                    Outcome::Applied
                } else {
                    Outcome::NoOp("stale run")
                }
            }
            Input::StartFailed => {
                if self.run.is_some() || !self.listening {
                    Outcome::NoOp("nothing was starting")
                } else {
                    self.listening = false;
                    Outcome::Applied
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
            Input::LivePages { rev, count } => {
                if rev != self.verse_rev() {
                    return (Outcome::NoOp("stale pages"), Vec::new());
                }
                self.count_pages(count);
                Outcome::Applied
            }
            Input::ReadingActive(v) => {
                self.reading = v;
                Outcome::Applied
            }
            Input::PreferencesLoaded(p) => {
                self.load_preferences(p, bible);
                Outcome::Applied
            }
            Input::SessionRestored(saved) => {
                self.restore_session(*saved, bible);
                Outcome::Applied
            }
            Input::SongRun { run, preview } => {
                self.set_song_run(run, preview);
                Outcome::Applied
            }
            Input::SongHeard { slide, seen } => self.song_heard(&slide, seen),
            Input::DeskShown(desk) => {
                self.desk = desk;
                Outcome::Applied
            }
            Input::Tick => Outcome::NoOp("time passed"),
        };
        self.feeds.note_order(self.now, own_change);
        if let Some(p) = self.live_passage()
            && verse_was != self.verse().map(|v| v.rev)
        {
            self.feeds.mark_presented(&p);
        }
        let mut effects = std::mem::take(&mut self.effects);
        if before != (self.live.clone(), self.other.clone(), self.on_air, self.black) {
            effects.insert(0, Effect::Render(self.program()));
        }
        (outcome, effects)
    }

}
