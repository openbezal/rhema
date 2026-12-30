//! Operator views, panels, settings, palette and keymap.
//!
//! The desk reads `&AppState` and changes `Core` only through [`dispatch`], which applies one
//! `rhema-core` [`Action`] and hands the resulting effects to the [`EffectSink`]. Everything else
//! in [`UiState`] is view-local (field text, browsed chapter, open dialog, toast).

#![forbid(unsafe_code)]

pub mod bible;
pub mod feeds;
pub mod icons;
pub mod keymap;
pub mod theme;
mod view;

use std::sync::Arc;

use rhema_core::{Action, Core, Effect, Input, OperatorVia, Outcome, Passage, Source};
use rune::{TextEdit, Tx};

pub use bible::BibleView;
pub use feeds::Feeds;
pub use view::{LIST_KEY, columns, desk, verse_key};

/// Where effects go: the effect runner in `rhema-app` (a stub sink until `rhema-output` lands).
pub trait EffectSink {
    fn run(&mut self, effects: Vec<Effect>);
}

/// Long-lived handles the desk calls into.
pub struct Services {
    pub bible: Arc<dyn BibleView + Send + Sync>,
    pub effects: Box<dyn EffectSink>,
}

/// The Rune app state: one `Core`, view-local UI state, service read models and handles.
pub struct AppState {
    pub core: Core,
    pub ui: UiState,
    pub feeds: Feeds,
    pub services: Services,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Product {
    #[default]
    Bible,
    Songs,
    Streaming,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMode {
    #[default]
    Keyword,
    Ai,
}

/// A question the operator must answer before an action applies (`Outcome::NeedsConfirm`).
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub question: String,
    pub action: Action,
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
    pub search_mode: SearchMode,
    /// The chapter the Bible list shows; follows Preview until the operator browses.
    pub browse: Option<(u8, u16)>,
    /// Keyword hits replacing the chapter (UI-70).
    pub results: Option<Vec<rhema_core::PassageRef>>,
    pub confirm: Option<Confirm>,
    /// Message and the feed-clock time it expires.
    pub toast: Option<(String, f64)>,
    pub picker_open: bool,
    pub help_open: bool,
    /// Key of the card or row under the pointer (reveals its actions).
    pub hovered: Option<String>,
    /// A row to scroll into view on the next poll (explicit navigation only, UI-77).
    pub reveal: Option<Reveal>,
    /// Added to the poll clock to give the feed clock (seconds).
    pub clock_offset: f64,
    /// Settings › Display › One-click live (UI-12), default off.
    pub one_click_live: bool,
}

impl AppState {
    pub fn new(core: Core, services: Services) -> Self {
        Self {
            core,
            ui: UiState::default(),
            feeds: Feeds::default(),
            services,
        }
    }

    pub fn bible(&self) -> &(dyn BibleView + Send + Sync) {
        &*self.services.bible
    }

    pub fn label(&self, p: Passage) -> String {
        bible::passage_label(self.bible(), &self.core.primary, p)
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.ui.toast = Some((msg.into(), self.feeds.now + 4.0));
    }
}

/// The one way the desk changes `Core` (CTL §1): apply, run effects, surface the outcome.
pub fn dispatch(s: &mut AppState, action: Action, via: OperatorVia) -> Outcome {
    let presents = matches!(
        action,
        Action::PresentPreview
            | Action::PresentPassage(_)
            | Action::VerseNext
            | Action::VersePrev
            | Action::ChapterNext
            | Action::ChapterPrev
            | Action::QueueNext
            | Action::QueuePrev
    );
    let navigates = presents
        || matches!(
            action,
            Action::PreviewSet(_) | Action::PreviewNext | Action::PreviewPrev
        );
    let input = Input::Action {
        action: action.clone(),
        source: Source::Operator(via),
    };
    let outcome = apply(s, input);
    if navigates && outcome == Outcome::Applied {
        // Explicit operator navigation: the Bible list follows Preview and reveals it if hidden.
        s.ui.browse = None;
        if let Some(p) = s.core.preview.or(s.core.live_passage()) {
            s.ui.reveal = Some(Reveal::if_hidden(verse_key(p.first())));
        }
    }
    match &outcome {
        Outcome::Applied if presents => {
            // UI-13: a verse going live also becomes Preview.
            if let Some(p) = s.core.live_passage()
                && s.core.preview != Some(p)
            {
                apply(
                    s,
                    Input::Action {
                        action: Action::PreviewSet(p),
                        source: Source::Operator(via),
                    },
                );
                s.ui.reveal = Some(Reveal::if_hidden(verse_key(p.first())));
            }
        }
        Outcome::Rejected(why) => {
            let why = why.clone();
            s.toast(why);
        }
        Outcome::NeedsConfirm(q) => {
            // UI-29 wording for going live; other questions read as `Core` asks them.
            let question = if matches!(action, Action::LiveToggle | Action::LiveSet(true)) {
                "Nothing is connected to show this. Go live anyway?".to_owned()
            } else {
                (*q).to_owned()
            };
            s.ui.confirm = Some(Confirm { question, action });
        }
        Outcome::NoOp(why) if matches!(*why, "End of book" | "Start of book") => s.toast(*why),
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

/// Facts from services (`OutputsAvailable`, detections) also enter through `Core::apply`.
pub fn apply(s: &mut AppState, input: Input) -> Outcome {
    let bible = s.services.bible.clone();
    let (outcome, effects) = s.core.apply(input, &*bible);
    if !effects.is_empty() {
        s.services.effects.run(effects);
    }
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
///
/// `Core` has only `QueueAdd` (queue what is in Preview), so this stages `p`, queues it and puts
/// the previous Preview back. A `queue.add_passage` action in `rhema-core` would remove the dance.
pub fn queue_passage(s: &mut AppState, p: Passage, source: &'static str) {
    let before = s.core.preview;
    let known: Vec<u64> = s.core.queue.iter().map(|q| q.id).collect();
    if s.core.preview != Some(p)
        && dispatch(s, Action::PreviewSet(p), OperatorVia::Ui) != Outcome::Applied
    {
        return;
    }
    let outcome = dispatch(s, Action::QueueAdd, OperatorVia::Ui);
    if let Some(prev) = before
        && prev != p
    {
        dispatch(s, Action::PreviewSet(prev), OperatorVia::Ui);
    }
    match outcome {
        Outcome::Applied => {
            let now = s.feeds.now;
            if let Some(item) = s.core.queue.iter().find(|q| !known.contains(&q.id)) {
                s.feeds
                    .queue_meta
                    .insert(item.id, feeds::QueueMeta { at: now, source });
            }
        }
        Outcome::NoOp(why) => s.toast(format!("{} is {why}", s.label(p))),
        _ => {}
    }
}

/// Escape, layered (CTL `ui.escape`): dialog → picker/help → search text → field focus → Clear.
pub fn escape(s: &mut AppState, tx: &mut Tx) {
    if s.ui.confirm.take().is_some() {
        return;
    }
    if s.ui.picker_open || s.ui.help_open {
        s.ui.picker_open = false;
        s.ui.help_open = false;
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
    if let Some(r) = bible::parse_reference(&q) {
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

/// `AppSpec::poll`: advances the feed clock, expires the toast and undo window, and performs a
/// pending explicit reveal in the Bible list.
pub fn poll(s: &mut AppState, t: f64, tx: &mut Tx) -> bool {
    let now = s.ui.clock_offset + t;
    let mut changed = false;
    if now.floor() != s.feeds.now.floor() {
        s.feeds.now = now;
        changed = true;
    }
    if s.ui.toast.as_ref().is_some_and(|(_, until)| now >= *until) {
        s.ui.toast = None;
        changed = true;
    }
    if s.feeds
        .undo
        .as_ref()
        .is_some_and(|(_, _, at)| now - at > 8.0)
    {
        s.feeds.undo = None;
    }
    match s.ui.reveal.take() {
        Some(Reveal { key, center: true }) => tx.scroll_center_in_instant(view::LIST_KEY, key),
        Some(Reveal { key, center: false }) => {
            tx.scroll_center_unless_visible_in_instant(view::LIST_KEY, key)
        }
        None => {}
    }
    let step = if s.feeds.listen.is_running() || s.ui.toast.is_some() {
        1.0
    } else {
        10.0
    };
    tx.wake_at(t.floor() + step);
    changed
}
