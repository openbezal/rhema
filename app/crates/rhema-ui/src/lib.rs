//! Operator views, panels, settings, palette and keymap.
//!
//! The desk reads `&AppState` and changes `Core` only through [`dispatch`], which applies one
//! `rhema-core` [`Action`] and hands the resulting effects to the [`EffectSink`]. Everything else
//! in [`UiState`] is view-local (field text, browsed chapter, open dialog, toast).

#![forbid(unsafe_code)]

pub mod bible;
pub mod data;
pub mod finder;
pub mod freeze;
pub mod icons;
pub mod keymap;
pub mod listening;
pub mod outputs;
pub mod settings;
pub mod setup;
pub mod update;
pub mod songs;
pub mod theme;
mod view;

use std::sync::Arc;

use rhema_core::{
    Action, CardKind, Core, Effect, Input, Millis, OperatorVia, Outcome, Passage, QueueOrigin, Source,
};
use rune::{TextEdit, Tx};

pub use bible::BibleView;
pub use listening::Listening;
pub use view::{LIST_KEY, columns, desk, screen_window, themes, verse_key};

/// Where effects go: the effect runner in `rhema-app` (`rhema-app::effects`).
pub trait EffectSink {
    fn run(&mut self, effects: Vec<Effect>);
    /// `Core` after every input: what to save, journal and publish.
    fn settled(&mut self, _core: &Core, _now: Millis) {}
    /// Work for the settings, journal and remote control services.
    fn data(&mut self, _req: data::DataRequest) {}
    /// Work for the song library.
    fn songs(&mut self, _req: songs::SongRequest) {}
    /// Look for new Bibles, hymnals and corrections.
    fn update_library(&mut self) {}
    /// Work for the service that keeps Rhema itself up to date.
    fn update_app(&mut self, _req: update::UpdateRequest) {}
    /// The app is quitting: finish writing. Must return within a couple of seconds.
    fn closing(&mut self) {}
    /// The saved themes changed (at start-up, and after every save, rename, import or delete).
    fn themes_changed(&mut self, _: themes::ThemesChanged) {}
    /// The outputs, or what they are doing, changed.
    fn outputs_changed(&mut self, _: &Core, _: &outputs::Outputs) {}
}

/// Long-lived handles the desk calls into.
pub struct Services {
    pub bible: Arc<dyn BibleView + Send + Sync>,
    pub effects: Box<dyn EffectSink>,
    pub themes: Box<dyn themes::ThemeLibrary>,
}

/// The Rune app state: one `Core`, view-local UI state, the listening bar and service handles.
pub struct AppState {
    pub core: Core,
    pub ui: UiState,
    pub themes: themes::ThemesState,
    pub listening: Listening,
    pub outputs: outputs::Outputs,
    pub songs: songs::SongsUi,
    pub setup: setup::SetupUi,
    pub update: update::UpdateUi,
    /// The feed clock (the app clock while running; fixed in snapshots). Every `Core` input is
    /// stamped with it.
    pub now: Millis,
    pub services: Services,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Product {
    #[default]
    Bible,
    Songs,
}

/// A question the operator must answer before an action applies (`Outcome::NeedsConfirm`).
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub question: String,
    pub action: Action,
}

/// A short message at the bottom of the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub text: String,
    pub until: Millis,
    /// Detection sections its Undo button brings back; no button when empty.
    pub undo: Vec<CardKind>,
    /// Undo puts back what was taken out of the playlist.
    pub undo_song: bool,
}

/// Scroll a Bible row into view: only if hidden (operator navigation), or centred.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reveal {
    pub key: String,
    pub center: bool,
}

impl Reveal {
    pub fn if_hidden(key: String) -> Self {
        Self { key, center: false }
    }
    pub fn center(key: String) -> Self {
        Self { key, center: true }
    }
}

/// View-local state only: nothing here is read by services (ARCH §3).
#[derive(Default)]
pub struct UiState {
    pub product: Product,
    pub search: TextEdit,
    /// The chapter the Bible list shows; follows Preview until the operator browses.
    pub browse: Option<(u8, u16)>,
    /// Keyword hits replacing the chapter (UI-70).
    pub results: Option<Vec<rhema_core::PassageRef>>,
    pub confirm: Option<Confirm>,
    pub toast: Option<Toast>,
    pub picker_open: bool,
    pub help_open: bool,
    /// Search everything, while it is open.
    pub finder: Option<Box<finder::Finder>>,
    /// Key of the card or row under the pointer (reveals its actions).
    pub hovered: Option<String>,
    /// A row to scroll into view on the next poll (explicit navigation only, UI-77).
    pub reveal: Option<Reveal>,
    /// How the operator is using each detection section (holds its list still).
    pub attention: freeze::Sections,
    /// Added to the poll clock to give the feed clock.
    pub clock_offset: Millis,
    /// Settings › Display › One-click live (UI-12), default off.
    pub one_click_live: bool,
    /// Whether the computer is being kept from sleeping.
    pub awake: bool,
    /// The microphone listening uses.
    pub mic: settings::MicOptions,
    /// The Settings screen.
    pub settings: settings::SettingsUi,
    /// Questions and banners about saved data.
    pub data: data::DataUi,
}

impl AppState {
    pub fn new(core: Core, services: Services) -> Self {
        services.bible.in_use(&core.primary, core.secondary.as_ref());
        Self {
            core,
            ui: UiState::default(),
            themes: themes::ThemesState::default(),
            listening: Listening::default(),
            outputs: outputs::Outputs::default(),
            songs: songs::SongsUi::default(),
            setup: setup::SetupUi::default(),
            update: update::UpdateUi::default(),
            now: Millis(0),
            services,
        }
    }

    pub fn bible(&self) -> &(dyn BibleView + Send + Sync) {
        &*self.services.bible
    }

    pub fn label(&self, p: Passage) -> String {
        bible::passage_label(self.bible(), &self.core.primary, &self.core.book_names, p)
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.ui.toast = Some(Toast {
            text: msg.into(),
            until: self.now.plus(4_000),
            undo: Vec::new(),
            undo_song: false,
        });
    }
}

/// The one way the desk changes `Core` (CTL §1): apply, run effects, surface the outcome.
pub fn dispatch(s: &mut AppState, action: Action, via: OperatorVia) -> Outcome {
    let navigates = matches!(
        action,
        Action::PresentPreview
            | Action::PresentPassage(_)
            | Action::PresentDetection(_)
            | Action::PresentParaphrase(_)
            | Action::PresentItem(_)
            | Action::Restore
            | Action::VerseNext
            | Action::VersePrev
            | Action::ChapterNext
            | Action::ChapterPrev
            | Action::QueueNext
            | Action::QueuePrev
            | Action::PreviewSet(_)
            | Action::PreviewNext
            | Action::PreviewPrev
    );
    let steps = matches!(action, Action::VerseNext | Action::VersePrev);
    if steps {
        outputs::count_live(s);
    }
    let input = Input::Action {
        action: action.clone(),
        source: Source::Operator(via),
    };
    let outcome = apply(s, input);
    if steps {
        // The desk says at once which part the step came to, not when the outputs have drawn it.
        outputs::count_live(s);
    }
    match &outcome {
        Outcome::Applied if navigates => {
            // Explicit operator navigation: the Bible list follows Preview and reveals it if hidden.
            s.ui.browse = None;
            if let Some(p) = s.core.preview {
                s.ui.reveal = Some(Reveal::if_hidden(verse_key(p.first())));
            }
        }
        Outcome::Rejected(why) => {
            let why = why.clone();
            s.toast(why);
        }
        Outcome::NeedsConfirm(q) => {
            s.ui.confirm = Some(Confirm {
                question: (*q).to_owned(),
                action,
            });
        }
        Outcome::NoOp(why) if songs::is_end(&outcome) || matches!(*why, "End of book" | "Start of book") => s.toast(*why),
        _ => {}
    }
    outcome
}

/// The operator answered "yes" to a pending confirmation.
pub fn confirm(s: &mut AppState) -> Outcome {
    match s.ui.confirm.take() {
        Some(c) => apply(s, Input::Confirmed(c.action)),
        None => Outcome::NoOp("nothing to confirm"),
    }
}

/// Facts from services (`OutputsAvailable`, detections) also enter through `Core::apply_at`.
/// `Core`'s messages for the operator are shown here; every other effect goes to the runner.
pub fn apply(s: &mut AppState, input: Input) -> Outcome {
    let bible = s.services.bible.clone();
    let used = (s.core.primary.clone(), s.core.secondary.clone());
    let (outcome, effects) = s.core.apply_at(input, s.now, &*bible);
    if (&used.0, &used.1) != (&s.core.primary, &s.core.secondary) {
        bible.in_use(&s.core.primary, s.core.secondary.as_ref());
    }
    let mut work = Vec::with_capacity(effects.len());
    for e in effects {
        match e {
            Effect::Notice(text) => s.toast(text),
            Effect::MainTheme(name) => {
                outputs::set_main_theme(s, &name);
                work.push(Effect::MainTheme(name));
            }
            e => {
                if let Effect::Listen(on) = e {
                    s.listening.asked(on, s.now);
                }
                work.push(e);
            }
        }
    }
    if !work.is_empty() {
        s.services.effects.run(work);
    }
    s.services.effects.settled(&s.core, s.now);
    outcome
}

/// A click on a verse: Preview, or straight to Live with One-click live (UI-10, UI-12).
pub fn pick(s: &mut AppState, p: Passage) {
    let action = if s.ui.one_click_live {
        Action::PresentPassage(p)
    } else {
        Action::PreviewSet(p)
    };
    dispatch(s, action, OperatorVia::Ui);
}

/// Double-click, Enter, Present, ▶: straight to Live (UI-11).
pub fn present(s: &mut AppState, p: Passage) {
    dispatch(s, Action::PresentPassage(p), OperatorVia::Ui);
}

/// Queue a specific passage without disturbing Preview.
pub fn queue_passage(s: &mut AppState, p: Passage, origin: QueueOrigin) {
    if let Outcome::NoOp(why) = dispatch(s, Action::QueueAddPassage(p, origin), OperatorVia::Ui) {
        s.toast(format!("{} is {why}", s.label(p)));
    }
}

/// Clear one detection section and offer Undo for as long as `Core` can bring it back (UI-66).
pub fn clear_section(s: &mut AppState, kind: CardKind) {
    if dispatch(s, Action::DetectionsClear(Some(kind)), OperatorVia::Ui) != Outcome::Applied {
        return;
    }
    // Clearing one section right after the other must not take away the first one's Undo.
    let undo: Vec<CardKind> = [CardKind::Direct, CardKind::Paraphrase]
        .into_iter()
        .filter(|k| s.core.feeds.can_undo_clear(*k, s.now))
        .collect();
    let what = match undo[..] {
        [CardKind::Direct] => "Direct references",
        [CardKind::Paraphrase] => "Paraphrases",
        _ => "Direct references and Paraphrases",
    };
    s.ui.toast = Some(Toast {
        text: format!("{what} cleared"),
        until: s.now.plus(rhema_core::feeds::UNDO_MS),
        undo,
        undo_song: false,
    });
}

/// The Undo button of a "… cleared" message.
pub fn undo_clear(s: &mut AppState) {
    let kinds = s.ui.toast.take().map(|t| t.undo).unwrap_or_default();
    for k in kinds {
        dispatch(s, Action::DetectionsUndoClear(Some(k)), OperatorVia::Ui);
    }
}

/// `listen.toggle`; [`apply`] shows the request in the listening bar, whoever made it.
pub fn toggle_listening(s: &mut AppState, via: OperatorVia) {
    dispatch(s, Action::ListenToggle, via);
}

/// Escape, layered (CTL `ui.escape`): dialog → picker/help → search text → field focus →
/// Outputs screen → Clear.
pub fn escape(s: &mut AppState, tx: &mut Tx) {
    if s.ui.confirm.take().is_some() || s.outputs.ask.take().is_some() {
        return;
    }
    if matches!(s.songs.ask, Some(songs::Ask::Leaving(_))) {
        songs::dismiss(s, tx);
        return;
    }
    if s.ui.data.dialog().is_some() {
        data::dismiss(s);
        return;
    }
    if s.ui.picker_open || s.ui.help_open || s.outputs.menu_open {
        s.ui.picker_open = false;
        s.outputs.menu_open = false;
        s.ui.help_open = false;
        return;
    }
    if s.outputs.open {
        if tx.text_focused() {
            tx.blur();
        } else {
            outputs::close(s);
        }
        return;
    }
    if s.ui.product == Product::Songs && songs::escape(s, tx) {
        return;
    }
    if tx.text_focused() {
        if !s.ui.search.text.is_empty() || s.ui.results.is_some() {
            s.ui.search.clear();
            s.ui.results = None;
        } else {
            tx.blur();
        }
        return;
    }
    if s.ui.results.is_some() {
        s.ui.results = None;
        return;
    }
    dispatch(s, Action::Clear, OperatorVia::Keyboard);
}

/// Enter in the reference field: go to the verse and stage it (UI-69), or list keyword hits
/// (UI-70).
pub fn submit_search(s: &mut AppState) {
    let q = s.ui.search.text.trim().to_owned();
    if q.is_empty() {
        return;
    }
    if let Some(r) = bible::parse_reference(&q, &s.core.book_names) {
        s.ui.results = None;
        s.ui.browse = Some((r.book, r.chapter));
        if r.verse.is_some()
            && let Some(p) = r.passage()
        {
            pick(s, p);
        }
        return;
    }
    let hits = s.bible().keyword_search(&s.core.primary, &q, 50);
    s.ui.results = Some(hits);
}

/// The × in the search field: empty it and go back to the chapter.
pub fn clear_search(s: &mut AppState, tx: &mut Tx) {
    s.ui.search.clear();
    s.ui.results = None;
    tx.focus(keymap::SEARCH_KEY, true);
}

/// The chapter the Bible list shows: browsed, else Preview's, else Live's, else Genesis 1.
pub fn shown_chapter(s: &AppState) -> (u8, u16) {
    s.ui.browse
        .or_else(|| s.core.preview.map(|p| (p.book, p.chapter)))
        .or_else(|| s.core.live_passage().map(|p| (p.book, p.chapter)))
        .unwrap_or((1, 1))
}

/// Previous / next chapter in the Bible list; browsing never changes Live (UI-75, UI-76).
pub fn browse_chapter(s: &mut AppState, delta: i32) {
    let (book, ch) = shown_chapter(s);
    let Some(info) = rhema_core::canon::book(book) else {
        return;
    };
    let next = ch as i32 + delta;
    if next >= 1 && next <= info.chapters as i32 {
        s.ui.browse = Some((book, next as u16));
        s.ui.results = None;
    }
}

/// `AppSpec::poll`: advances the feed clock, lets `Core` expire old cards, releases a held
/// detection list once the operator has left it, expires the toast, and performs a pending explicit reveal in
/// the Bible list. Rune runs it at the start of a frame, before input, and again after handlers.
pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    let before = s.now;
    s.now = s.now.max(s.ui.clock_offset.plus((t.max(0.0) * 1000.0).round() as u64));
    let mut changed = false;
    if s.now.0 / 1000 != before.0 / 1000 {
        apply(s, Input::Tick);
        changed = true;
    }
    // An emptied search field brings the chapter back, however it was emptied (UI-70).
    if s.ui.results.is_some() && s.ui.search.text.trim().is_empty() {
        s.ui.results = None;
        changed = true;
    }
    changed |= freeze::sync(s);
    songs::show_desk(s);
    changed |= songs::poll(s, tx);
    changed |= finder::poll(s, tx);
    changed |= outputs::poll(s);
    changed |= update::poll(s);
    // A computer that falls asleep takes the screens down with it.
    let awake = s.listening.bar.is_running() || s.outputs.settings.outputs.iter().any(|o| o.enabled);
    if s.ui.awake != awake {
        s.ui.awake = awake;
        tx.set_keep_awake(awake);
    }
    let (themes_changed, look_again) = view::themes::poll(s);
    changed |= themes_changed;
    if s.ui.toast.as_ref().is_some_and(|m| s.now >= m.until) {
        s.ui.toast = None;
        changed = true;
    }
    match s.ui.reveal.take() {
        Some(Reveal { key, center: true }) => tx.scroll_center_in_instant(view::LIST_KEY, key),
        Some(Reveal { key, center: false }) => {
            tx.scroll_center_unless_visible_in_instant(view::LIST_KEY, key)
        }
        None => {}
    }
    let (live, (step, _)) = (s.core.verse_rev(), s.core.live_page());
    if s.outputs.take_new_part(live, step) {
        tx.scroll_center_in_instant(view::LIVE_LIST_KEY, view::ON_AIR_PART_KEY);
    }
    let busy = s.listening.bar.is_running()
        || s.ui.toast.is_some()
        || !s.core.feeds.paraphrases.is_empty();
    tx.wake_at(t.floor() + if busy { 1.0 } else { 10.0 });
    if let Some(wait) = look_again {
        tx.wake_after(wait);
    }
    if let Some(due) = freeze::next_release(s) {
        tx.wake_after(std::time::Duration::from_millis(listening::since(due, s.now)));
    }
    changed
}
