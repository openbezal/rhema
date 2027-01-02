//! The Themes screen (04-outputs §8–9): a gallery of real theme pictures and a builder that
//! edits a draft. Only [`save`] lets a change out, as a new revision of a saved theme.

mod builder;
mod canvas;
mod color;
mod dialogs;
mod fields;
mod gallery;
mod library;
mod panel;
mod picture;
mod place;
mod popover;
mod sample;
mod state;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rhema_core::{Action, CardKind, Desk, Input, OperatorVia, OutputSpec};
use rhema_program::Theme;
use rhema_program::theme::CLASSIC_DARK;
use rune::{CloseResponse, El, FileDialogOptions, Key, KeyEvent, QuitResponse, Tx, col};

pub use library::{BuiltinsOnly, ChosenVideo, Job, ThemeLibrary, ThemesChanged};
pub use place::{Grip, Guide, Part};
pub use sample::Sample;
pub use state::{Ask, Builder, ColorField, Menu, Page, TextPart, Then, ThemesState};

use state::{Slow, Waiting};

use crate::{AppState, Product, apply, dispatch, freeze, settings};
use rhema_program::theme::LayoutKind;

/// File name ending of an exported theme.
pub const FILE_ENDING: &str = "rhematheme";

/// The screen under the top bar.
pub(super) fn screen(s: &AppState, w: f32, body_h: f32) -> El {
    let body = match (&s.themes.page, &s.themes.builder) {
        (Page::Builder, Some(b)) => builder::view(s, b, w, body_h),
        _ => gallery::view(s, w, body_h),
    };
    col().key("themes-screen").w_full().child(body)
}

/// Popovers and questions, over everything.
pub(super) fn overlays(s: &AppState, hgt: f32) -> Vec<El> {
    let mut out = Vec::new();
    if s.themes.is_open() {
        out.extend(popover::view(s, hgt));
        out.extend(dialogs::view(s));
    }
    out
}

// ---- finding themes -------------------------------------------------------------------------

pub fn find(s: &AppState, id: &str) -> Option<Arc<Theme>> {
    s.services.themes.all().into_iter().find(|t| t.id == id)
}

/// The theme the main output draws with; Classic Dark until one is chosen.
pub fn main_theme_id(s: &AppState) -> String {
    let all = s.services.themes.all();
    s.core
        .main_theme
        .as_ref()
        .and_then(|n| all.iter().find(|t| t.name.eq_ignore_ascii_case(n)))
        .map_or_else(|| CLASSIC_DARK.to_owned(), |t| t.id.clone())
}

/// The outputs drawing with theme `id`, by name.
pub fn used_by(s: &AppState, id: &str) -> Vec<String> {
    let all = &s.outputs.settings.in_use();
    let mut order: Vec<&OutputSpec> = all.outputs.iter().collect();
    order.sort_by_key(|o| !o.main);
    order
        .into_iter()
        .filter_map(|o| {
            let has = |what| o.shows(what) && theme_of(s, o, what) == id;
            // Only said when the output's other words look different.
            match (has(Desk::Bible), has(Desk::Songs)) {
                (false, false) => None,
                (true, false) if o.songs => Some(format!("{} (Bible)", o.name)),
                (false, true) if o.bible => Some(format!("{} (songs)", o.name)),
                _ => Some(o.name.clone()),
            }
        })
        .collect()
}

/// The theme an output has for verses or for songs.
fn theme_of(s: &AppState, o: &OutputSpec, what: Desk) -> String {
    let main = s.outputs.settings.main_for(Desk::Bible).is_some_and(|m| m.id == o.id);
    if what == Desk::Bible && main { main_theme_id(s) } else { o.theme_for(what).to_owned() }
}

/// The main output's theme for verses or for songs.
pub fn main_theme_for(s: &AppState, what: Desk) -> String {
    s.outputs.settings.main_for(what).map_or_else(|| main_theme_id(s), |o| theme_of(s, o, what))
}

/// "Main output", "Main output and Stream", "Main output, Stream and Foyer".
pub(super) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// The theme shown large in the gallery.
fn selected(s: &AppState) -> Option<Arc<Theme>> {
    let all = s.services.themes.all();
    let main = main_theme_id(s);
    let want = s.themes.selected.as_deref().unwrap_or(&main);
    all.iter().find(|t| t.id == want).or_else(|| all.first()).cloned()
}

// ---- telling the rest of the app ------------------------------------------------------------

/// Tell `Core` which themes exist and hand the saved ones to the outputs. Called at start-up
/// and after every change to the library. The outputs redraw themselves when a theme they use
/// has a new revision, so nothing else is sent.
pub fn publish(s: &mut AppState, moved: Option<(String, String)>) {
    let main_was = main_name(s);
    let themes = s.services.themes.all();
    let names = themes.iter().map(|t| Arc::from(t.name.as_str())).collect();
    let images = themes.iter().filter_map(|t| Some((t.background.asset()?.to_owned(), picture::image_of(s, t)?))).collect();
    // A video that cannot be found is told too, so that the outputs say so.
    let videos = themes.iter().filter_map(|t| t.background.video()).map(|v| (v.to_owned(), s.services.themes.video(v).unwrap_or_default())).collect();
    apply(s, Input::ThemesAvailable(names));
    s.services.effects.themes_changed(ThemesChanged { themes: themes.clone(), images, videos, moved: moved.clone() });
    crate::outputs::themes_changed(s, &themes, moved.as_ref());
    // The main output is told by name: only when it draws with another theme from now on.
    if let Some((from, to)) = moved
        && let Some(to) = themes.iter().find(|t| t.id == to)
        && main_was.0 == from
        && main_was.1.as_deref() != Some(to.name.as_str())
    {
        dispatch(s, Action::ThemeSet(to.name.clone()), OperatorVia::Ui);
    }
}

fn main_name(s: &AppState) -> (String, Option<String>) {
    // Before the library changes under it, `main_theme` still names a theme; afterwards the
    // caller passes the id it had.
    (s.themes.main_before.clone().unwrap_or_else(|| main_theme_id(s)), s.core.main_theme.as_ref().map(|n| n.to_string()))
}

/// Change the library, then publish. `moved` gives the outputs that must change theme.
fn change<T>(s: &mut AppState, f: impl FnOnce(&mut dyn ThemeLibrary) -> Result<T, String>, moved: impl FnOnce(&T) -> Option<(String, String)>) -> Option<T> {
    s.themes.main_before = Some(main_theme_id(s));
    let out = match f(&mut *s.services.themes) {
        Ok(v) => {
            let moved = moved(&v);
            publish(s, moved);
            Some(v)
        }
        Err(why) => {
            s.toast(why);
            None
        }
    };
    s.themes.main_before = None;
    out
}

// ---- getting around -------------------------------------------------------------------------

pub fn open_gallery(s: &mut AppState) {
    // Both detection lists are off screen from now on, so nothing would report leaving them.
    for section in [CardKind::Direct, CardKind::Paraphrase] {
        freeze::note(s, section, |a| *a = freeze::Attention::default());
    }
    s.themes.page = Page::Gallery;
    s.themes.builder = None;
    s.themes.menu = None;
}

/// Open `id` for editing. A built-in is opened as a copy that only exists once it is saved.
pub fn edit(s: &mut AppState, id: &str) {
    let Some(t) = find(s, id) else { return };
    let mut theme = (*t).clone();
    let copy_of = theme.builtin.then(|| theme.id.clone());
    if copy_of.is_some() {
        theme.name = s.services.themes.free_name(&format!("{} (Custom)", theme.name));
        theme.id = String::new();
        theme.builtin = false;
    }
    start(s, Builder::new(theme, false, copy_of));
}

/// Start a new theme from a plain full-screen or lower-third layout.
pub fn create(s: &mut AppState, lower_third: bool) {
    let from = if lower_third { Theme::lower_thirds() } else { Theme::classic_dark() };
    let name = s.services.themes.free_name(if lower_third { "New lower third" } else { "New theme" });
    start(s, Builder::new(Theme { id: String::new(), name, builtin: false, ..from }, true, None));
}

fn start(s: &mut AppState, b: Builder) {
    s.themes.menu = None;
    s.themes.rename = None;
    s.themes.builder = Some(b);
    s.themes.page = Page::Builder;
}

/// Go somewhere else, asking first when there are unsaved edits. Returns whether it went.
pub fn leave(s: &mut AppState, then: Then) -> bool {
    s.themes.menu = None;
    if s.themes.builder.as_ref().is_some_and(Builder::is_dirty) {
        s.themes.ask = Some(Ask::Leave(then));
        return false;
    }
    go(s, then);
    true
}

fn go(s: &mut AppState, then: Then) {
    s.themes.ask = None;
    s.themes.builder = None;
    s.themes.rename = None;
    s.themes.page = match then {
        Then::Gallery => Page::Gallery,
        _ => Page::Closed,
    };
    match then {
        Then::Desk(p) => s.ui.product = p,
        Then::Settings => settings::open(s, s.ui.settings.last),
        _ => {}
    }
}

/// The answer to "Save changes first?".
pub(super) fn answer_leave(s: &mut AppState, keep: bool, tx: &mut Tx) {
    let Some(Ask::Leave(then)) = s.themes.ask else { return };
    s.themes.ask = None;
    if keep && !save(s) {
        // It could not be saved and the message says why: stay with the draft.
        tx.cancel_quit();
        return;
    }
    go(s, then);
    match then {
        Then::CloseWindow => tx.close_window(),
        Then::Quit => tx.quit(),
        Then::Gallery | Then::Desk(_) | Then::Settings => {}
    }
}

pub(super) fn answer_cancel(s: &mut AppState, tx: &mut Tx) {
    if s.themes.ask.take() == Some(Ask::Leave(Then::Quit)) {
        tx.cancel_quit();
    }
}

/// `App::on_close_request`: unsaved edits ask first.
pub fn on_close_request(s: &mut AppState, _: &mut Tx) -> CloseResponse {
    if crate::songs::may_close(s, Then::CloseWindow) && leave(s, Then::CloseWindow) { CloseResponse::Close } else { CloseResponse::Defer }
}

/// `App::on_quit_request`: unsaved edits ask first.
pub fn on_quit_request(s: &mut AppState, _: &mut Tx) -> QuitResponse {
    if crate::songs::may_close(s, Then::Quit) && leave(s, Then::Quit) { QuitResponse::Quit } else { QuitResponse::Defer }
}

// ---- changing themes ------------------------------------------------------------------------

/// Keep the draft as a new revision and let the outputs draw with it. The only way out for a
/// draft.
pub fn save(s: &mut AppState) -> bool {
    fields::commit(s);
    let Some(b) = &s.themes.builder else { return false };
    let (draft, copy_of) = (b.to_save(), b.copy_of.clone());
    // Outputs using the built-in move to the copy. A renamed theme "moves" to itself, so the
    // main output, which is told by name, learns the new one.
    let kept = change(s, |lib| lib.save(&draft), |kept| Some((copy_of.unwrap_or_else(|| kept.id.clone()), kept.id.clone())));
    let Some(kept) = kept else { return false };
    s.themes.selected = Some(kept.id.clone());
    if let Some(b) = &mut s.themes.builder {
        b.saved(&kept);
    }
    s.toast(format!("{} saved", kept.name));
    true
}

pub fn duplicate(s: &mut AppState, id: &str) {
    if let Some(t) = change(s, |lib| lib.duplicate(id), |_| None) {
        s.themes.selected = Some(t.id.clone());
    }
}

/// Use a theme for verses on the main output.
pub fn use_on_main(s: &mut AppState, id: &str) {
    if let Some(t) = find(s, id) {
        dispatch(s, Action::ThemeSet(t.name.clone()), OperatorVia::Ui);
    }
}

/// Use a theme for songs on their main output.
pub fn use_for_songs(s: &mut AppState, id: &str) {
    crate::outputs::set_theme(s, Desk::Songs, id);
}

/// Ask before deleting, naming the outputs that use the theme (OUT-77).
pub fn ask_delete(s: &mut AppState, id: &str) {
    let Some(t) = find(s, id) else { return };
    if t.builtin {
        s.toast("Built-in themes can't be deleted");
        return;
    }
    let to = [CLASSIC_DARK.to_owned(), main_theme_id(s)].into_iter().find(|o| o != id).unwrap_or_default();
    s.themes.ask = Some(Ask::Delete { id: id.to_owned(), to });
}

pub(super) fn answer_delete(s: &mut AppState) {
    let Some(Ask::Delete { id, to }) = s.themes.ask.take() else { return };
    let Some(t) = find(s, &id) else { return };
    let used = !used_by(s, &id).is_empty();
    if change(s, |lib| lib.remove(&id), |_| used.then(|| (id.clone(), to.clone()))).is_some() {
        s.themes.selected = None;
        s.toast(format!("{} deleted", t.name));
    }
}

pub(super) fn commit_rename(s: &mut AppState) {
    let Some(r) = s.themes.rename.take() else { return };
    let name = r.edit.text.trim().to_owned();
    if find(s, &r.id).is_none_or(|t| t.name == name) {
        return;
    }
    change(s, |lib| lib.rename(&r.id, &name), |t| Some((t.id.clone(), t.id.clone())));
}

/// Bring in a theme file. A file that isn't one says so and changes nothing. It may hold a video,
/// so it is read away from the desk; [`poll`] takes it from there.
pub fn import_file(s: &mut AppState, file: &Path) {
    let job = s.services.themes.read_file(file);
    let slow = Slow::Import(in_background(job));
    s.themes.slow.push(slow);
}

pub fn export_file(s: &mut AppState, id: &str, file: &Path) {
    let file = if file.extension().is_none() { file.with_extension(FILE_ENDING) } else { file.to_owned() };
    match s.services.themes.export(id, &file) {
        Ok(job) => s.themes.slow.push(Slow::Export(in_background(job))),
        Err(why) => s.toast(why),
    }
}

/// Use an image file as the draft's background.
pub fn choose_image(s: &mut AppState, file: &Path) {
    match s.services.themes.add_image(file) {
        Ok(asset) => {
            if let Some(b) = &mut s.themes.builder {
                b.edit("", |t| panel::set_image(t, asset));
            }
        }
        Err(why) => s.toast(why),
    }
}

/// Use a video or animated GIF as the draft's background, once it is checked and copied.
pub fn choose_video(s: &mut AppState, file: &Path) {
    let job = s.services.themes.add_video(file);
    if let Some(b) = &mut s.themes.builder {
        b.edit("", |t| {
            if t.background.video().is_none() {
                panel::set_video(t, ChosenVideo { asset: String::new(), source: None });
            }
        });
        b.copying = Some(in_background(job));
    }
}

/// Run a job on a thread of its own: a long copy must not hold up the shared ones.
fn in_background<T: Send + 'static>(job: Job<T>) -> Waiting<T> {
    let (tell, told) = std::sync::mpsc::channel();
    // Without a thread the channel is closed, which `Waiting::done` reports.
    let _ = std::thread::Builder::new().name("theme-files".into()).spawn(move || {
        let _ = tell.send(job());
    });
    Waiting(told)
}

/// Take in finished copies, and keep the canvas's video playing. Part of `rhema_ui::poll`; the
/// second result is when to look again.
pub(crate) fn poll(s: &mut AppState) -> (bool, Option<Duration>) {
    let mut changed = false;
    if let Some(done) = s.themes.builder.as_mut().and_then(|b| b.copying.as_ref()?.done()) {
        changed = true;
        if let Some(b) = &mut s.themes.builder {
            b.copying = None;
        }
        match done {
            Ok(video) => {
                if video.source.is_some() {
                    s.toast("There was no room to copy the video, so Rhema plays your own file. Keep it where it is.");
                }
                if let Some(b) = &mut s.themes.builder {
                    b.edit("", |t| panel::set_video(t, video));
                }
            }
            Err(why) => s.toast(why),
        }
    }
    let (mut still, before) = (Vec::new(), s.themes.slow.len());
    for slow in std::mem::take(&mut s.themes.slow) {
        match &slow {
            Slow::Import(w) => match w.done() {
                Some(Ok(t)) => {
                    if let Some(t) = change(s, |lib| lib.import(t), |_| None) {
                        s.themes.selected = Some(t.id.clone());
                        s.toast(format!("{} imported", t.name));
                    }
                }
                Some(Err(why)) => s.toast(why),
                None => still.push(slow),
            },
            Slow::Export(w) => match w.done() {
                Some(Ok(())) => s.toast("Theme exported"),
                Some(Err(why)) => s.toast(why),
                None => still.push(slow),
            },
        }
    }
    changed |= still.len() != before;
    let waiting = !still.is_empty() || s.themes.builder.as_ref().is_some_and(|b| b.copying.is_some());
    s.themes.slow = still;

    let open = s.themes.page == Page::Builder;
    let asset = s.themes.builder.as_ref().filter(|_| open).and_then(|b| b.draft().background.video()).filter(|v| !v.is_empty()).map(str::to_owned);
    s.services.themes.play(asset.as_deref());
    let problem = asset.as_deref().and_then(|a| s.services.themes.video_problem(a));
    if problem != s.themes.video_problem {
        s.themes.video_problem = problem;
        changed = true;
    }
    let again = if waiting {
        Some(Duration::from_millis(100))
    } else {
        asset.map(|_| Duration::from_millis(500))
    };
    (changed, again)
}

fn dialog(title: &str, filter: (&str, &[&str])) -> FileDialogOptions {
    FileDialogOptions {
        title: title.into(),
        filters: vec![(filter.0.into(), filter.1.iter().map(|e| (*e).to_owned()).collect())],
        ..FileDialogOptions::default()
    }
}

pub(super) fn ask_import(tx: &mut Tx) {
    tx.open_file(dialog("Import a theme", ("Rhema theme", &[FILE_ENDING])), |s: &mut AppState, r, _| match r {
        Ok(Some(file)) => import_file(s, &file),
        Ok(None) => {}
        Err(_) => s.toast("The file window could not open"),
    });
}

pub(super) fn ask_export(s: &AppState, id: &str, tx: &mut Tx) {
    let Some(t) = find(s, id) else { return };
    let id = id.to_owned();
    let clean: String = t.name.chars().map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '-' }).collect();
    let options = FileDialogOptions { file_name: Some(format!("{clean}.{FILE_ENDING}")), ..dialog("Export this theme", ("Rhema theme", &[FILE_ENDING])) };
    tx.save_file(options, move |s: &mut AppState, r, _| match r {
        Ok(Some(file)) => export_file(s, &id, &file),
        Ok(None) => {}
        Err(_) => s.toast("The file window could not open"),
    });
}

pub(super) fn ask_image(tx: &mut Tx) {
    tx.open_file(dialog("Choose a background image", ("Images", &["png", "jpg", "jpeg", "webp", "gif"])), |s: &mut AppState, r, _| match r {
        // Rhema shows every GIF as a video: most of them move.
        Ok(Some(file)) if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) => choose_video(s, &file),
        Ok(Some(file)) => choose_image(s, &file),
        Ok(None) => {}
        Err(_) => s.toast("The file window could not open"),
    });
}

pub(super) fn ask_video(tx: &mut Tx) {
    tx.open_file(dialog("Choose a background video", ("Videos", &["mp4", "m4v", "mov", "gif"])), |s: &mut AppState, r, _| match r {
        Ok(Some(file)) => choose_video(s, &file),
        Ok(None) => {}
        Err(_) => s.toast("The file window could not open"),
    });
}

/// Change the draft from a control. `group` gathers one gesture into one undo step.
pub(super) fn edit_draft(s: &mut AppState, group: &str, f: impl FnOnce(&mut Theme)) {
    if let Some(b) = &mut s.themes.builder {
        b.edit(group, f);
    }
}

// ---- keyboard -------------------------------------------------------------------------------

/// Keys while Themes is open. `Some(consumed)` when this screen has dealt with the key; `None`
/// leaves it to the desk. Only LIVE, Black, Clear and the keys of other pages get through: arrows, Enter and Escape must
/// never change what is on air from here.
pub(crate) fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if s.ui.confirm.is_some() || s.ui.help_open {
        return None;
    }
    let typing = tx.text_focused();
    let held = tx.key_repeat();
    if s.themes.ask.is_some() {
        if matches!(ev.key, Key::Escape) {
            answer_cancel(s, tx);
            return Some(true);
        }
        return Some(false);
    }
    match &ev.key {
        Key::Command(c) => match c {
            's' if s.themes.page == Page::Builder => {
                if !held {
                    save(s);
                }
                Some(true)
            }
            'z' | 'y' if !typing => {
                if let Some(b) = &mut s.themes.builder {
                    if *c == 'y' || ev.mods.shift { b.redo() } else { b.undo() }
                    tx.instant();
                }
                Some(true)
            }
            _ => Some(false),
        },
        Key::Escape => {
            if !held {
                escape(s, tx);
            }
            Some(true)
        }
        _ if typing => Some(false),
        Key::Left | Key::Right | Key::Up | Key::Down if tx.focused().is_none() => {
            let step = if ev.mods.shift { 10.0 } else { 1.0 };
            let (dx, dy) = match ev.key {
                Key::Left => (-step, 0.0),
                Key::Right => (step, 0.0),
                Key::Up => (0.0, -step),
                _ => (0.0, step),
            };
            canvas::nudge(s, dx, dy);
            tx.instant();
            Some(true)
        }
        Key::Text(t) if !ev.mods.shift && matches!(t.as_str(), "l" | "L" | "b" | "B" | "c" | "C") => None,
        // The other pages, unless a theme is being edited.
        Key::Text(t) if !ev.mods.shift && s.themes.page == Page::Gallery && matches!(t.as_str(), "o" | "O" | "t" | "T") => None,
        Key::Text(t) if t == "?" => None,
        _ => Some(false),
    }
}

/// Escape, one layer at a time; it never reaches the outputs from here.
fn escape(s: &mut AppState, tx: &mut Tx) {
    if s.themes.menu.take().is_some() {
        return;
    }
    if s.themes.rename.take().is_some() {
        return;
    }
    if let Some(b) = &mut s.themes.builder {
        if b.field.take().is_some() || tx.text_focused() {
            tx.blur();
            return;
        }
        leave(s, Then::Gallery);
        return;
    }
    leave(s, Then::Desk(s.ui.product));
}

/// The Themes button in the top bar.
pub(crate) fn toggle(s: &mut AppState) {
    if s.ui.settings.is_open() {
        settings::close(s);
        open_gallery(s);
    } else if s.themes.is_open() {
        leave(s, Then::Desk(s.ui.product));
    } else {
        crate::outputs::close(s);
        open_gallery(s);
    }
}

/// Back to the desk, asking first about a theme that is not saved.
pub(super) fn close(s: &mut AppState) {
    if s.themes.builder.is_some() {
        fields::commit(s);
    }
    leave(s, Then::Desk(s.ui.product));
}

/// A product tab in the top bar.
pub(crate) fn to_product(s: &mut AppState, p: Product) {
    settings::close(s);
    if s.themes.is_open() {
        leave(s, Then::Desk(p));
    } else {
        s.ui.product = p;
    }
}

/// Whether the draft's elements are placed by hand.
pub(super) fn by_hand(t: &Theme) -> bool {
    matches!(t.layout, LayoutKind::Free(_))
}
