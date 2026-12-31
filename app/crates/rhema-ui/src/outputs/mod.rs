//! Outputs as the desk knows them: the operator's settings, what each output reports, the real
//! pictures, and the changes the Outputs screen makes. The work itself is done by the app's
//! output service behind [`OutputsControl`].

use std::collections::BTreeMap;
use std::sync::Arc;

use rhema_core::{OutputsShow, ClearMode, Desk, DisplayKey, Input, Live, LiveContent, Millis, OutputId, OutputKind, OutputSettings, OutputSpec, OutputState, Passage, PresentRev, ProgramState, SongCue, TranslationCode};
use rhema_program::Theme;
use rune::{Pixels, TextEdit};

use crate::AppState;

mod changes;
pub use changes::{add, answer, cancel_edit, choose_display, covers_desk, duplicate, edit, remove, retry, save, select, set_enabled, set_monitor, uncover_desk};

/// The output service, as the desk drives it. Nothing here may block the desk.
pub trait OutputsControl {
    /// The settings changed: start, stop and edit whatever differs.
    fn apply(&mut self, settings: &OutputSettings);
    /// Start an output that failed again, or (`None`) drawing itself.
    fn retry(&mut self, id: Option<OutputId>);
    /// Draw this in the Preview monitor. It never reaches an output (OUT-46).
    fn preview(&mut self, program: Arc<ProgramState>);
    /// How these outputs split what is Live right now, and what is in Preview. Asked before every
    /// step, so it is never out of date; it measures a verse the first time only.
    fn parts(&self, of: &[OutputId]) -> (PresentRev, Parts);
    fn preview_parts(&self, of: &[OutputId]) -> Parts;
    /// Where this output splits what is Live right now.
    fn word_ends(&self, _id: OutputId) -> Option<(PresentRev, WordEnds)> {
        None
    }
    /// What happened since the last call.
    fn poll(&mut self) -> Vec<OutputEvent>;
    /// Whether the outputs' pictures, and Preview's, are on the desk now. Only told when it changes.
    fn watched(&mut self, _outputs: bool, _preview: bool) {}
    /// A display was connected, removed or changed.
    fn displays_changed(&mut self) {}
    /// The program is quitting: end the feeds.
    fn close(&mut self) {}
    /// Whether everything asked for has been drawn.
    fn is_settled(&self) -> bool {
        true
    }
}

/// News from the output service.
#[derive(Clone)]
pub enum OutputEvent {
    Status(BTreeMap<OutputId, OutputReport>),
    Displays(Vec<DisplayChoice>),
    /// Whether anyone can see an output now (OUT-60).
    Audience(bool),
    /// Drawing has a problem, in words for the operator; `None` = all well.
    Problem(Option<String>),
    /// A new verse was split, for the screen or for Preview.
    Split,
    /// Some words in Preview do not fit, even at the smallest size.
    PreviewCutOff(bool),
    /// The picture each output sends, to show in the desk.
    Pictures(BTreeMap<OutputId, Pixels>),
    /// What each full-screen window shows.
    Screens(BTreeMap<OutputId, Pixels>),
    PreviewPicture(Pixels),
    Notice(String),
}

/// One output's news.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputReport {
    pub state: OutputState,
    /// Connected receivers of a feed, if known.
    pub receivers: Option<u32>,
    /// Some words of what is Live do not fit, even at the smallest size.
    pub cut_off: bool,
}

/// A connected display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayChoice {
    pub key: DisplayKey,
    pub label: String,
    /// The Rhema window is on it.
    pub has_desk: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeChoice {
    pub id: Arc<str>,
    pub name: Arc<str>,
}

/// How many parts each running output splits a verse into, by its own theme and size (OUT-07).
/// While none is running it is the one the Main output panel shows, so a service can be tried
/// out on the desk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts(pub BTreeMap<OutputId, u16>);

impl Parts {
    /// The steps to go through: as many as the output with the most parts has.
    pub fn count(&self) -> u16 {
        self.0.values().copied().max().unwrap_or(1).max(1)
    }
    /// The output that needs them all, unless the one the operator is looking at does.
    pub fn split_by(&self, shown: Option<OutputId>) -> Option<OutputId> {
        let n = self.count();
        let most = |id: &OutputId| self.0.get(id) == Some(&n);
        if n == 1 || shown.is_some_and(|id| most(&id)) { None } else { self.0.keys().copied().find(most) }
    }
    /// The part `id` shows at a step, and how many it has: it stays on its last one (OUT-08).
    pub fn at(&self, id: OutputId, step: u16) -> Option<(u16, u16)> {
        self.0.get(&id).map(|n| (step.min(n.saturating_sub(1)), *n))
    }
}

/// Where each part of what is Live ends, as a count of words from the first verse's start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordEnds {
    pub primary: Vec<usize>,
    pub secondary: Option<Vec<usize>>,
}

/// What is known about the staged verse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewInfo {
    pub parts: Parts,
    pub cut_off: bool,
}

/// A change to the outputs, applied at once or after a question.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Save(OutputSpec),
    Remove(OutputId),
    Enable(OutputId, bool),
}

/// A question about a change that the audience may notice (OUT-27, OUT-62).
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub title: String,
    pub detail: String,
    pub keep: &'static str,
    pub go: &'static str,
    pub then: Change,
}

/// What Preview was last drawn for.
/// The verse and how it is shown, or on the Songs desk (`Some`) the staged slide.
type PreviewKey = (Option<Passage>, TranslationCode, Option<TranslationCode>, Option<Option<SongCue>>);

/// Everything the desk knows about outputs.
#[derive(Default)]
pub struct Outputs {
    pub settings: OutputSettings,
    /// The page the operator is on. Each has its own Main output panel.
    pub desk: Desk,
    pub reports: BTreeMap<OutputId, OutputReport>,
    pub displays: Vec<DisplayChoice>,
    pub themes: Vec<ThemeChoice>,
    pub problem: Option<String>,
    /// Whether the outputs' pictures, and Preview's, are on the desk, as the service was last told.
    pub(crate) watched: Option<(bool, bool)>,
    /// The picture each output sends.
    pub pictures: BTreeMap<OutputId, Pixels>,
    /// What full-screen windows show, by output.
    pub screens: BTreeMap<OutputId, Pixels>,
    pub preview: Option<Pixels>,
    pub preview_info: PreviewInfo,
    /// How what is Live is split.
    pub parts: Parts,
    /// Where the output with the most parts splits it, to mark the part on air (UI-92).
    pub ends: Option<(PresentRev, WordEnds)>,
    /// The part Live display was last scrolled to.
    marked: Option<(PresentRev, u16)>,
    pub control: Option<Box<dyn OutputsControl>>,

    // The Outputs screen.
    pub open: bool,
    pub selected: Option<OutputId>,
    /// Whether the settings shown are those for the Bible or those for songs.
    pub editing_for: Desk,
    /// Edits not saved yet, kept while the operator looks at another output.
    pub drafts: BTreeMap<OutputId, OutputSpec>,
    pub name: TextEdit,
    pub ask: Option<Ask>,
    /// The Main output panel's list of outputs is open.
    pub menu_open: bool,
    /// `G` was pressed; `O` opens the screen until then.
    pub chord_until: Option<Millis>,
    preview_key: Option<PreviewKey>,
    preview_rev: u64,
}

impl Outputs {
    /// The output the Main output panel shows on this page.
    pub fn monitored(&self) -> Option<&OutputSpec> {
        self.settings.monitored(self.desk)
    }

    /// Which outputs that are on are for the Bible, songs or both (OUT-68).
    fn shows(&self) -> OutputsShow {
        let used = self.settings.in_use();
        let any = |bible, songs| used.outputs.iter().any(|o| o.enabled && (o.bible, o.songs) == (bible, songs));
        OutputsShow { bible_alone: any(true, false), songs_alone: any(false, true), both: any(true, true) }
    }

    /// Outputs are on, but none of them shows what this page is for.
    pub fn none_shows_this(&self) -> bool {
        let used = self.settings.in_use();
        let mut on = used.outputs.iter().filter(|o| o.enabled).peekable();
        on.peek().is_some() && !on.any(|o| o.shows(self.desk))
    }

    /// What `id` is doing. An output that is on but has not reported yet is starting.
    pub fn report(&self, id: OutputId) -> OutputReport {
        let enabled = self.settings.get(id).is_some_and(|o| o.enabled);
        match self.reports.get(&id) {
            _ if !enabled => OutputReport::default(),
            Some(r) => r.clone(),
            None => OutputReport { state: OutputState::Opening, ..OutputReport::default() },
        }
    }

    /// Whether stopping `id` could be noticed: it is running, or nobody knows (OUT-62).
    pub fn may_be_seen(&self, id: OutputId) -> bool {
        matches!(self.report(id).state, OutputState::Live | OutputState::Opening)
    }

    /// The outputs whose parts make the steps: the ones that are running. While none is, it is the
    /// one on the desk, so that a verse can be tried out; nobody else sees it.
    fn counted(&self) -> Vec<OutputId> {
        let on: Vec<OutputId> = self.settings.outputs.iter().map(|o| o.id).filter(|id| self.may_be_seen(*id)).collect();
        if on.is_empty() { self.settings.monitored(self.desk).map(|o| o.id).into_iter().collect() } else { on }
    }

    /// Whether something needs the operator's attention (UI-32).
    pub fn needs_attention(&self) -> bool {
        self.problem.is_some() || self.settings.outputs.iter().any(|o| matches!(self.report(o.id).state, OutputState::Error(_) | OutputState::WaitingForDisplay))
    }

    /// The connected display an output is set to use, if it is there.
    pub fn display_of(&self, spec: &OutputSpec) -> Option<&DisplayChoice> {
        let keys: Vec<DisplayKey> = self.displays.iter().map(|d| d.key.clone()).collect();
        self.displays.get(spec.display.as_ref()?.find(&keys)?)
    }

    pub fn theme_name(&self, id: &str) -> Arc<str> {
        self.themes.iter().find(|t| *t.id == *id).map_or_else(|| "Missing theme".into(), |t| t.name.clone())
    }

    /// The output being edited: with its unsaved changes, if any.
    pub fn editing(&self) -> Option<&OutputSpec> {
        let id = self.selected?;
        self.drafts.get(&id).or_else(|| self.settings.get(id))
    }
    pub fn is_edited(&self, id: OutputId) -> bool {
        self.drafts.get(&id).is_some_and(|d| self.settings.get(id) != Some(d))
    }

    /// One line on what `id` is doing, for the operator.
    pub fn status_line(&self, id: OutputId) -> String {
        let Some(o) = self.settings.get(id) else { return String::new() };
        let r = self.report(id);
        match r.state {
            OutputState::Off => "Off".into(),
            OutputState::Opening => "Starting…".into(),
            OutputState::Live => match (o.kind, r.receivers) {
                (OutputKind::Display, _) => format!("Showing on {}", self.display_name(o)),
                (_, Some(0)) => "Sending · nobody is receiving".into(),
                (_, Some(1)) => "Sending · 1 receiver".into(),
                (_, Some(n)) => format!("Sending · {n} receivers"),
                (_, None) => "Sending".into(),
            },
            OutputState::WaitingForDisplay if o.display.is_none() => "Choose a display".into(),
            OutputState::WaitingForDisplay => format!("Waiting for {}", self.display_name(o)),
            OutputState::Error(e) => e,
        }
    }

    /// "Part 1 of 2", naming the output that splits the verse when it is not the one shown:
    /// "Lower Thirds: part 1 of 2". `None` when there is only one part.
    pub fn part_line(&self, (step, count): (u16, u16)) -> Option<String> {
        if count < 2 {
            return None;
        }
        let shown = self.settings.monitored(self.desk).map(|o| o.id);
        let by = self.parts.split_by(shown).and_then(|id| self.settings.get(id));
        Some(match by {
            Some(o) => format!("{}: part {} of {count}", o.name, step + 1),
            None => format!("Part {} of {count}", step + 1),
        })
    }

    /// Where the parts of what is Live end, if it has more than one.
    pub fn split_of(&self, live: PresentRev) -> Option<&WordEnds> {
        self.ends.as_ref().filter(|(rev, e)| *rev == live && e.primary.len() > 1).map(|(_, e)| e)
    }

    /// A part has come on air that Live display has not been scrolled to yet.
    pub(crate) fn take_new_part(&mut self, live: PresentRev, step: u16) -> bool {
        let now = self.split_of(live).map(|_| (live, step));
        let new = now.is_some() && now != self.marked;
        self.marked = now;
        new
    }

    /// "2 parts" the staged verse will have, or "Lower Thirds: 2 parts".
    pub fn preview_line(&self) -> Option<String> {
        let parts = &self.preview_info.parts;
        let n = parts.count();
        let shown = self.settings.monitored(self.desk).map(|o| o.id);
        let by = parts.split_by(shown).and_then(|id| self.settings.get(id));
        (n > 1).then(|| by.map_or_else(|| format!("{n} parts"), |o| format!("{}: {n} parts", o.name)))
    }

    fn display_name(&self, o: &OutputSpec) -> String {
        match self.display_of(o) {
            Some(d) => d.label.clone(),
            None => o.display.as_ref().and_then(|k| k.name.clone()).unwrap_or_else(|| "its display".into()),
        }
    }
}

/// Open the Outputs screen (top bar, `G` `O`), at `id` if given.
pub fn open(s: &mut AppState, id: Option<OutputId>) {
    let o = &mut s.outputs;
    o.open = true;
    o.editing_for = o.desk;
    o.menu_open = false;
    let id = id.or(o.selected).filter(|id| o.settings.get(*id).is_some()).or_else(|| o.settings.monitored(o.desk).map(|m| m.id));
    if let Some(id) = id {
        select(s, id);
    }
}

/// The operator went to the other page.
pub(crate) fn show_desk(s: &mut AppState, desk: Desk) {
    s.outputs.desk = desk;
    s.outputs.menu_open = false;
    count_parts(s);
}

/// Close it. Unsaved edits are dropped, as with any Cancel.
pub fn close(s: &mut AppState) {
    s.outputs.open = false;
    s.outputs.ask = None;
    s.outputs.drafts.clear();
}

/// Load settings into the desk and start what is turned on.
pub fn load(s: &mut AppState, settings: OutputSettings) {
    s.outputs.settings = settings.sanitized();
    s.outputs.drafts.clear();
    changes::start(s);
    if let Some(id) = s.outputs.selected {
        let id = s.outputs.settings.get(id).or(s.outputs.settings.main()).map(|o| o.id);
        if let Some(id) = id {
            select(s, id);
        }
    }
}

/// The saved themes changed: what outputs can choose from now. Outputs using the first theme of
/// `moved` use the second from now on (OUT-77). The service has already been told.
pub(crate) fn themes_changed(s: &mut AppState, themes: &[Arc<Theme>], moved: Option<&(String, String)>) {
    let mut list: Vec<ThemeChoice> = themes.iter().map(|t| ThemeChoice { id: t.id.as_str().into(), name: t.name.as_str().into() }).collect();
    list.sort_by_key(|t| t.name.to_lowercase());
    let o = &mut s.outputs;
    o.themes = list;
    let mut any = false;
    if let Some((from, to)) = moved {
        for spec in o.settings.outputs.iter_mut().chain(o.drafts.values_mut()) {
            for what in [Desk::Bible, Desk::Songs] {
                if spec.theme_for(what) == from {
                    spec.set_theme(what, to.clone());
                    any = true;
                }
            }
        }
    }
    if any {
        changes::push(s);
    }
}

/// The operator (or a voice command) picked a theme for verses: the main output's.
pub fn set_main_theme(s: &mut AppState, name: &str) {
    set_theme(s, Desk::Bible, name);
}

/// Pick a theme, by name or id, for verses or for songs on their main output.
pub fn set_theme(s: &mut AppState, what: Desk, name: &str) {
    let o = &mut s.outputs;
    let Some(theme) = o.themes.iter().find(|t| *t.id == *name || t.name.eq_ignore_ascii_case(name)).map(|t| t.id.to_string()) else { return };
    let main = o.settings.main_for(what).map(|m| m.id);
    if let Some(m) = main.and_then(|id| o.settings.get_mut(id)).filter(|m| m.theme_for(what) != theme) {
        m.set_theme(what, theme);
        changes::push(s);
    }
}

/// Take in news from the service, and keep Preview's picture up to date. Part of `rhema_ui::poll`.
pub(crate) fn poll(s: &mut AppState) -> bool {
    let shows = s.outputs.shows();
    if s.core.shows != shows {
        crate::apply(s, Input::OutputsShow(shows));
    }
    // Settings is a panel with the desk still in sight around it.
    let desk = !s.themes.is_open();
    let watched = (desk, desk && !s.outputs.open);
    if s.outputs.watched != Some(watched)
        && let Some(c) = s.outputs.control.as_mut()
    {
        c.watched(watched.0, watched.1);
        s.outputs.watched = Some(watched);
    }
    let events = s.outputs.control.as_mut().map(|c| c.poll()).unwrap_or_default();
    let mut changed = !events.is_empty();
    let news = events.iter().any(|e| matches!(e, OutputEvent::Status(_)));
    for e in events {
        event(s, e);
    }
    if news {
        s.services.effects.outputs_changed(&s.core, &s.outputs);
    }
    changed |= s.outputs.open && changes::sync_name(s);
    changed |= sync_preview(s);
    changed
}

/// Apply one piece of news.
pub fn event(s: &mut AppState, e: OutputEvent) {
    match e {
        OutputEvent::Status(r) => {
            s.outputs.reports = r;
            count_parts(s);
        }
        OutputEvent::Displays(d) => s.outputs.displays = d,
        OutputEvent::Audience(yes) => {
            crate::apply(s, Input::OutputsAvailable(yes));
            if yes && !s.core.on_air {
                // The question was "nobody can see this, go live anyway?" (OUT-61).
                s.ui.confirm = None;
            }
        }
        OutputEvent::Problem(p) => s.outputs.problem = p,
        OutputEvent::Split => count_parts(s),
        OutputEvent::PreviewCutOff(yes) => s.outputs.preview_info.cut_off = yes,
        OutputEvent::Pictures(p) => s.outputs.pictures = p,
        OutputEvent::Screens(p) => s.outputs.screens = p,
        OutputEvent::PreviewPicture(p) => s.outputs.preview = Some(p),
        OutputEvent::Notice(text) => s.toast(text),
    }
}

/// Count the steps through what is Live. Every way to press Next or Previous comes through here
/// first, so a press never goes by an old count: not right after a verse is shown, nor after an
/// output changed (OUT-08).
pub(crate) fn count_live(s: &mut AppState) {
    let of = s.outputs.counted();
    let Some((rev, parts)) = s.outputs.control.as_ref().map(|c| c.parts(&of)) else { return };
    let count = parts.count();
    // The same output the "Part 1 of 2" line speaks of.
    let shown = s.outputs.monitored().map(|o| o.id);
    let by = if count > 1 { parts.split_by(shown).or(shown) } else { None };
    s.outputs.ends = by.and_then(|id| s.outputs.control.as_ref()?.word_ends(id));
    s.outputs.parts = parts;
    if (s.core.pages.rev, s.core.pages.count) != (rev, count) {
        crate::apply(s, Input::LivePages { rev, count });
    }
}

fn count_parts(s: &mut AppState) {
    count_live(s);
    let of = s.outputs.counted();
    if let Some(c) = &s.outputs.control {
        s.outputs.preview_info.parts = c.preview_parts(&of);
    }
}

fn sync_preview(s: &mut AppState) -> bool {
    let song = (s.core.desk == Desk::Songs).then(|| s.core.songs.preview_cue().cloned());
    let key = (s.core.preview, s.core.primary.clone(), s.core.secondary.clone(), song);
    if s.outputs.control.is_none() || s.outputs.preview_key.as_ref() == Some(&key) {
        return false;
    }
    let bible = s.services.bible.clone();
    let content = match &key.3 {
        Some(cue) => cue.clone().map(|c| LiveContent::Song(Arc::new(c))),
        None => s.core.preview_content(&*bible),
    };
    let content = content.unwrap_or(LiveContent::Cleared(ClearMode::Background));
    let o = &mut s.outputs;
    o.preview_key = Some(key);
    o.preview_rev += 1;
    let live = Live { rev: PresentRev(o.preview_rev), content, by_operator: true };
    if let Some(c) = &mut o.control {
        c.preview(Arc::new(ProgramState { live, on_air: true, black: false, desk: s.core.desk, other: None }));
    }
    true
}

#[cfg(test)]
mod tests;
