//! The window-wide keymap (07-control §2), installed with `App::on_key_capture`. Single-key verbs
//! never fire while a text field has focus or a menu or dialog is open (CTL-14), nor as part of a
//! modifier chord; ⌘K (Ctrl+K off a Mac) works everywhere, and ⌘F on both desks.

use rhema_core::{Action, OperatorVia};
use rune::{Key, KeyEvent, Mods, Tx};

use crate::{AppState, Product, dispatch, escape, outputs, settings, songs, themes, toggle_listening, view};

/// Names a shortcut as this computer's keyboard does: "⌘K" on a Mac, "Ctrl+K" elsewhere.
#[cfg(target_os = "macos")]
macro_rules! cmd {
    ($key:literal) => { concat!("⌘", $key) };
}
#[cfg(not(target_os = "macos"))]
macro_rules! cmd {
    ($key:literal) => { concat!("Ctrl+", $key) };
}
/// "⇧A" on a Mac, "Shift+A" elsewhere.
#[cfg(target_os = "macos")]
macro_rules! shift {
    ($key:literal) => { concat!("⇧", $key) };
}
#[cfg(not(target_os = "macos"))]
macro_rules! shift {
    ($key:literal) => { concat!("Shift+", $key) };
}
/// "⇧⌘Z" on a Mac, "Ctrl+Shift+Z" elsewhere.
#[cfg(target_os = "macos")]
macro_rules! shift_cmd {
    ($key:literal) => { concat!("⇧⌘", $key) };
}
#[cfg(not(target_os = "macos"))]
macro_rules! shift_cmd {
    ($key:literal) => { concat!("Ctrl+Shift+", $key) };
}
pub(crate) use {cmd, shift, shift_cmd};

/// Every binding by what it is for, for the shortcut sheet and Settings (UI-98).
/// Settings names every group, so one more here is one more there (the length sees to it).
/// Two spaces part keys that each do it. The app's tests press every key and compare with this list.
pub const GROUPS: [(&str, &[(&str, &str)]); 5] = [
    (
        "On screen",
        &[
            ("L", "LIVE on / off"),
            ("B", "Black"),
            ("C", "Clear"),
            ("Enter", "Show Preview on screen"),
            ("Space  →", "Next part or verse on screen"),
            ("←", "Previous part or verse on screen"),
            ("{  }", "Previous / next chapter on screen"),
        ],
    ),
    (
        "Preview and Queue",
        &[
            ("↑  ↓", "Move Preview"),
            ("Q", "Queue Preview"),
            ("[  ]", "Previous / next in Queue"),
            (concat!("/  ", cmd!("F")), "Search the Bible"),
        ],
    ),
    (
        "Songs",
        &[
            ("Space  →", "Next slide on screen"),
            ("←", "Previous slide on screen"),
            ("1–9", "Show Nth part of the song"),
            ("[  ]", "Previous / next song on screen"),
            ("↑  ↓  K  J", "Move Preview"),
            ("Q", "Add the open song to the playlist"),
            (concat!("/  ", cmd!("F")), "Search songs"),
            (cmd!("E"), "Edit the song"),
            (cmd!("S"), "Save the song being edited"),
            ("F", "Follow the singing"),
        ],
    ),
    (
        "Listening",
        &[
            ("S", "Start / stop listening"),
            ("1–9", "Show Nth direct reference"),
            (shift!("1–9"), "Show Nth paraphrase"),
            (shift!("A"), "Auto"),
            ("F", "Follow"),
        ],
    ),
    (
        "Rhema",
        &[
            (cmd!("K"), "Search everything"),
            ("Esc", "Close · clear field · Clear screen"),
            ("O", "Outputs"),
            ("T", "Themes"),
            (shift!("Esc"), "Turn off a screen that covers this window"),
            (cmd!(","), "Settings"),
            ("?", "Shortcuts"),
        ],
    ),
];

/// The theme builder's own keys, shown in Settings.
pub const BUILDER: (&str, &[(&str, &str)]) = (
    "Theme builder",
    &[
        (cmd!("S"), "Save the theme"),
        (cmd!("Z"), "Undo"),
        (concat!(shift_cmd!("Z"), "  ", cmd!("Y")), "Redo"),
        ("← → ↑ ↓", "Move the selected part"),
        (if cfg!(target_os = "macos") { "⇧ + arrow" } else { "Shift + arrow" }, "Move it ten times as far"),
        ("Esc", "Close · back to the themes"),
    ],
);

/// Tooltip text with its shortcut: "Clear (C)".
pub fn tip(label: &str, key: &str) -> String {
    format!("{label} ({key})")
}

pub const SEARCH_KEY: &str = "bible-search";

/// `App::on_key_capture` handler. Returns true when the key was consumed.
///
/// Rune keeps keys that belong to an input-method composition away from this hook.
pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // The first-time screen covers the desk, so no key may change what is behind it.
    if s.setup.open {
        if matches!(ev.key, Key::Enter | Key::Escape) && !tx.key_repeat() {
            crate::setup::close(s);
        }
        return true;
    }
    if s.ui.finder.is_some() {
        return crate::finder::on_key(s, ev, tx);
    }
    // A question about songs or hymnals is asked over every page, and nothing gets past it.
    if s.songs.ask.is_some() {
        if matches!(ev.key, Key::Escape) {
            songs::dismiss(s, tx);
            return true;
        }
        return false;
    }
    if matches!(ev.key, Key::Command(',')) {
        // A question waits for its answer.
        if !tx.key_repeat() && s.ui.confirm.is_none() && s.ui.data.dialog().is_none() {
            view::settings::toggle(s);
        }
        return true;
    }
    if matches!(ev.key, Key::Command('k')) {
        if !tx.key_repeat() {
            crate::finder::open(s, tx);
        }
        return true;
    }
    if s.ui.settings.is_open()
        && let Some(consumed) = settings::on_key(s, ev, tx)
    {
        return consumed;
    }
    if s.themes.is_open()
        && let Some(consumed) = themes::on_key(s, ev, tx)
    {
        return consumed;
    }
    let on_songs = s.ui.product == Product::Songs && !s.outputs.open;
    // Chords work everywhere, even in a field.
    if let Key::Command(c) = ev.key {
        if on_songs && matches!(c, 's' | 'e') && s.songs.ask.is_none() {
            match c {
                's' if s.songs.editing().is_some() => songs::save_edit(s),
                'e' if s.songs.editing().is_some() => songs::cancel_edit(s),
                'e' => songs::edit_open(s),
                _ => return false,
            }
            return true;
        }
        if c != 'f' {
            return false;
        }
        // A question waits for its answer; menus give way to the search field.
        if s.ui.confirm.is_none() && s.outputs.ask.is_none() && s.ui.data.dialog().is_none() {
            crate::outputs::close(s);
            s.outputs.menu_open = false;
            s.ui.picker_open = false;
            s.ui.help_open = false;
            if s.songs.ask.is_none() {
                tx.focus(if s.ui.product == Product::Songs { songs::SEARCH_KEY } else { SEARCH_KEY }, true);
            }
        }
        return true;
    }
    if chorded(ev) {
        return false;
    }
    // The first press acts; holding the key must not flip a toggle back, walk Escape on to Clear,
    // or answer a question the same press asked.
    let held = tx.key_repeat();
    if matches!(ev.key, Key::Escape) {
        if !held && !(ev.mods.shift && outputs::uncover_desk(s)) {
            escape(s, tx);
        }
        return true;
    }
    if tx.text_focused() {
        return false;
    }
    if s.ui.confirm.is_some() {
        // A focused dialog button keeps its own Enter.
        if matches!(ev.key, Key::Enter) && !tx.focus_within("confirm") {
            if !held {
                crate::confirm(s);
            }
            return true;
        }
        return false;
    }
    // Questions about saved data are answered with their own buttons.
    if s.outputs.ask.is_some() || s.ui.data.dialog().is_some() {
        return false; // answered with its buttons, never by a stray Enter
    }
    if s.outputs.menu_open {
        return false;
    }
    let help_key = matches!(&ev.key, Key::Text(t) if t == "?");
    if s.ui.picker_open || (s.ui.help_open && !help_key) {
        return false;
    }
    let letter = match &ev.key {
        Key::Text(t) if !ev.mods.shift => t.to_lowercase(),
        _ => String::new(),
    };
    // The pages: the same key goes there and back.
    if matches!(letter.as_str(), "o" | "t") {
        if held {
            return true;
        }
        match (letter.as_str(), s.outputs.open) {
            ("o", true) => outputs::close(s),
            ("o", false) => outputs::open(s, None),
            _ => themes::toggle(s),
        }
        return true;
    }
    // Only what is always safe works while the Outputs screen covers the desk.
    if s.outputs.open && !matches!(letter.as_str(), "l" | "b" | "c") {
        return false;
    }
    if on_songs && s.songs.is_asking() {
        return false;
    }
    // A focused control keeps the keys it uses itself: Space, Enter and the arrows (CTL §2).
    let on_control = tx.focused().is_some();
    if on_songs && let Some(done) = on_song_key(s, ev, tx, on_control) {
        return done;
    }
    let action = match &ev.key {
        Key::Enter | Key::Right | Key::Left | Key::Down | Key::Up if on_control => return false,
        Key::Enter => Action::PresentPreview,
        Key::Right => Action::VerseNext,
        Key::Left => Action::VersePrev,
        Key::Down => Action::PreviewNext,
        Key::Up => Action::PreviewPrev,
        Key::Text(t) => match (t.as_str(), ev.mods.shift) {
            (" ", _) if on_control => return false,
            (" ", _) => Action::VerseNext,
            ("l" | "L", false) => Action::LiveToggle,
            ("b" | "B", false) => Action::Black,
            ("c" | "C", false) => Action::Clear,
            ("q" | "Q", false) => Action::QueueAdd,
            ("f" | "F", false) => Action::FollowToggle,
            ("a" | "A", true) => Action::AutoToggle,
            ("s" | "S", false) => Action::ListenToggle,
            ("]", _) => Action::QueueNext,
            ("[", _) => Action::QueuePrev,
            ("}", _) => Action::ChapterNext,
            ("{", _) => Action::ChapterPrev,
            ("/", _) => {
                tx.focus(SEARCH_KEY, true);
                return true;
            }
            ("?", _) => {
                if !held {
                    s.ui.help_open = !s.ui.help_open;
                }
                return true;
            }
            (d, shift) => match digit(d, shift) {
                Some((n, false)) => Action::PresentDetection(n),
                Some((n, true)) => Action::PresentParaphrase(n),
                None => return false,
            },
        },
        _ => return false,
    };
    if held && !steps(&action) {
        return true;
    }
    if action == Action::ListenToggle {
        toggle_listening(s, OperatorVia::Keyboard);
    } else {
        dispatch(s, action, OperatorVia::Keyboard);
    }
    true
}

/// The keys that mean something else on the Songs desk (SONG §13.2). `None` leaves the key to the
/// ones both desks share.
fn on_song_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx, on_control: bool) -> Option<bool> {
    let held = tx.key_repeat();
    let action = match &ev.key {
        Key::Enter | Key::Right | Key::Left | Key::Down | Key::Up if on_control => return Some(false),
        Key::Right => Action::SongNext,
        Key::Left => Action::SongPrev,
        Key::Down | Key::Up => {
            songs::step_preview(s, matches!(ev.key, Key::Down));
            return Some(true);
        }
        Key::Text(t) => match (t.as_str(), ev.mods.shift) {
            (" ", _) if on_control => return Some(false),
            (" ", _) => Action::SongNext,
            ("]", _) => Action::SongNextItem,
            ("[", _) => Action::SongPrevItem,
            ("j" | "J" | "k" | "K", false) => {
                songs::step_preview(s, t.eq_ignore_ascii_case("j"));
                return Some(true);
            }
            ("q" | "Q", false) => {
                if !held {
                    songs::add_open(s);
                }
                return Some(true);
            }
            ("/", _) => {
                tx.focus(songs::SEARCH_KEY, true);
                return Some(true);
            }
            ("f" | "F", false) => Action::SongFollowToggle,
            // Verses are not on this desk, so their keys must not put one on screen.
            ("{" | "}", _) | ("a" | "A", true) => return Some(true),
            (d, shift) => match digit(d, shift) {
                Some((n, false)) => Action::SongJump(u16::from(n)),
                Some((_, true)) => return Some(true),
                None => return None,
            },
        },
        _ => return None,
    };
    if !held || matches!(action, Action::SongNext | Action::SongPrev) {
        dispatch(s, action, OperatorVia::Keyboard);
    }
    Some(true)
}

/// Whether the key is part of a Ctrl / Alt / Cmd / Windows-key chord rather than a plain press.
/// Brackets are the exception with Alt or AltGr, which many European keyboards need to type them.
fn chorded(ev: &KeyEvent) -> bool {
    let Mods {
        cmd,
        alt,
        ctrl,
        logo,
        ..
    } = ev.mods;
    let types_bracket = matches!(&ev.key, Key::Text(t) if matches!(t.as_str(), "[" | "]" | "{" | "}"))
        && alt
        && !logo
        && (ctrl || !cmd);
    (cmd || alt || ctrl || logo) && !types_bracket
}

/// Actions that move one step per press, and keep moving while the key is held.
fn steps(a: &Action) -> bool {
    matches!(
        a,
        Action::VerseNext
            | Action::VersePrev
            | Action::PreviewNext
            | Action::PreviewPrev
            | Action::ChapterNext
            | Action::ChapterPrev
            | Action::QueueNext
            | Action::QueuePrev
    )
}

/// `1`–`9` (and the symbols Shift gives them on a US layout) → (n, shifted).
fn digit(t: &str, shift: bool) -> Option<(u8, bool)> {
    const SHIFTED: [&str; 9] = ["!", "@", "#", "$", "%", "^", "&", "*", "("];
    match t.as_bytes() {
        [d @ b'1'..=b'9'] => Some((d - b'0', shift)),
        _ if shift => SHIFTED.iter().position(|s| *s == t).map(|i| (i as u8 + 1, true)),
        _ => None,
    }
}
