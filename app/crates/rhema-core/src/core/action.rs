//! Operator and remote commands, and what `Core::apply` takes in and gives back (CTL §1).

use std::sync::Arc;

use super::*;
use crate::feeds::{CardIn, CardKind, RunId, Segment};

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
    /// Bring back what Clear took off, at the same part.
    Restore,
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
    /// Empty one detection section, or both with `None`; undoable for 8 s (UI-66).
    DetectionsClear(Option<CardKind>),
    /// Bring back one section, or with `None` whatever the last clear emptied.
    DetectionsUndoClear(Option<CardKind>),
    DetectionsDismiss(u64),
    SuggestionsApply,
    /// The Paraphrases list is being looked at (UI-60); unfreezing applies pending updates.
    ParaphrasesFreeze(bool),
    /// Show the direct references that arrived while the list was held (UI-55).
    DirectApply,
    /// The Direct references list is being looked at (UI-55); unfreezing applies pending updates.
    DirectFreeze(bool),
    ListenToggle,
    /// Main output theme by name, matched case-insensitively.
    ThemeSet(String),
    /// Automatic-present confidence threshold in thousandths, clamped to 500–1000.
    DetectThreshold(u16),
    ReadingStop,
    SessionNew,
    /// Stage a song slide in the Songs Preview.
    SongPreview(CueKey),
    SongPresent(CueKey),
    SongNext,
    SongPrev,
    /// Present the n-th "Jump to" part of the song in Preview, 1-based.
    SongJump(u16),
    SongNextItem,
    SongPrevItem,
    /// Whether the song on screen moves along with the singing (SONG-142).
    SongFollowSet(bool),
    SongFollowToggle,
}

impl Action {
    /// Stable snake_case id used in logs, keymap, palette and remote (CTL §1).
    pub fn id(&self) -> &'static str {
        use Action::*;
        match self {
            LiveToggle => "live.toggle", LiveSet(_) => "live.set", Black => "output.black",
            Clear => "output.clear", ClearModeSet(_) => "output.clear_mode",
            PreviewSet(_) => "present.item", PreviewNext => "preview.next", PreviewPrev => "preview.prev",
            PresentPreview => "present.preview", Restore => "output.restore", PresentPassage(_) => "present.item",
            VerseNext => "verse.next", VersePrev => "verse.prev",
            ChapterNext => "chapter.next", ChapterPrev => "chapter.prev",
            QueueAdd => "queue.add", QueueNext => "queue.next", QueuePrev => "queue.prev",
            QueueRemove(_) => "queue.remove", QueueClear => "queue.clear",
            AutoSet(_) => "auto.set", AutoToggle => "auto.toggle",
            FollowSet(_) => "follow.set", FollowToggle => "follow.toggle",
            TranslationSet(_) => "translation.set", SecondarySet(_) => "translation.secondary",
            OutputFade(_) => "output.fade", PresentDetection(_) => "present.detection",
            PresentParaphrase(_) => "present.paraphrase", PresentItem(_) => "present.item",
            QueueAddPassage(..) => "queue.add", DetectionsClear(_) => "detections.clear",
            DetectionsUndoClear(_) => "detections.undo_clear", DetectionsDismiss(_) => "detections.dismiss",
            SuggestionsApply => "suggestions.apply", ParaphrasesFreeze(_) => "suggestions.freeze",
            DirectApply => "detections.apply", DirectFreeze(_) => "detections.freeze",
            ListenToggle => "listen.toggle", ThemeSet(_) => "theme.set",
            DetectThreshold(_) => "detect.threshold", ReadingStop => "reading.stop", SessionNew => "session.new",
            SongPreview(_) => "song.preview_slide", SongPresent(_) => "song.present_slide",
            SongNext => "song.next", SongPrev => "song.prev", SongJump(_) => "song.jump",
            SongNextItem => "song.next_item", SongPrevItem => "song.prev_item",
            SongFollowSet(_) => "song.follow_set", SongFollowToggle => "song.follow_toggle",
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
    /// What the outputs that are on are set to show.
    OutputsShow(OutputsShow),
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
    /// A start that never became a run (no mic, bad key, no network).
    StartFailed,
    /// Why Listen cannot start (no input device, no key), or `None` when it can.
    ListenBlocked(Option<String>),
    /// Installed theme names, for `theme.set`.
    ThemesAvailable(Vec<Arc<str>>),
    ReadingActive(bool),
    /// The output that needs the most parts for what is Live at `rev` needs `count`.
    LivePages { rev: PresentRev, count: u16 },
    /// Saved preferences, once at launch and after an import.
    PreferencesLoaded(Preferences),
    /// The operator chose to continue a session left open by the last run. Live stays as it is.
    SessionRestored(Box<SavedSession>),
    /// The slides Next walks through, after a song or playlist was opened or edited. Never touches
    /// Live. `preview` is where Preview goes; without it Preview stays if its slide is still there.
    SongRun { run: Arc<[SongCue]>, preview: Option<CueKey> },
    /// The singers are at another slide of the song on screen, heard while Live was at `seen`. The
    /// only way a song moves without the operator (SONG-143).
    SongHeard { slide: CueKey, seen: PresentRev },
    /// The operator switched between Bible and Songs.
    DeskShown(Desk),
    /// Time passed: expires old cards and undo windows when nothing else is happening.
    Tick,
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
    /// Show this 0-based part of what is Live at `rev`; an output with fewer stays on its last
    /// (OUT-08).
    Page { rev: PresentRev, page: u16 },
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
