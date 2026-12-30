//! The window-wide keymap (07-control §2), installed with `App::on_key_capture`. Single-key verbs
//! never fire while a text field has focus or a menu or dialog is open (CTL-14), nor as part of a
//! modifier chord; ⌘K works everywhere.

use rhema_core::{Action, OperatorVia};
use rune::{Key, KeyEvent, Mods, Tx};

use crate::{AppState, dispatch, escape, outputs, settings, themes, toggle_listening, view};

/// Every binding by what it is for, for the shortcut sheet and Settings (UI-98).
pub const GROUPS: &[(&str, &[(&str, &str)])] = &[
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
            ("/  ⌘K", "Search the Bible"),
        ],
    ),
    (
        "Listening",
        &[
            ("S", "Start / stop listening"),
            ("1–9", "Show Nth direct reference"),
            ("⇧1–9", "Show Nth paraphrase"),
            ("⇧A", "Auto"),
            ("F", "Follow"),
        ],
    ),
    (
        "Rhema",
        &[
            ("Esc", "Close · clear field · Clear screen"),
            ("G O", "Outputs"),
            ("⇧Esc", "Turn off a screen that covers this window"),
            ("⌘,", "Settings"),
            ("?", "Shortcuts"),
        ],
    ),
];

/// The theme builder's own keys, shown in Settings.
pub const BUILDER: (&str, &[(&str, &str)]) = (
    "Theme builder",
    &[
        ("⌘S", "Save the theme"),
        ("⌘Z", "Undo"),
        ("⇧⌘Z  ⌘Y", "Redo"),
        ("← → ↑ ↓", "Move the selected part"),
        ("⇧ + arrow", "Move it ten times as far"),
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
    if matches!(ev.key, Key::Command(',')) {
        // A question waits for its answer.
        if !tx.key_repeat() && s.ui.confirm.is_none() && s.ui.data.dialog().is_none() {
            view::settings::toggle(s);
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
    // Chords work everywhere, even in a field.
    if let Key::Command(c) = ev.key {
        if c != 'k' {
            return false;
        }
        // A question waits for its answer; menus give way to the search field.
        if s.ui.confirm.is_none() && s.outputs.ask.is_none() && s.ui.data.dialog().is_none() {
            crate::outputs::close(s);
            s.outputs.menu_open = false;
            s.ui.picker_open = false;
            s.ui.help_open = false;
            tx.focus(SEARCH_KEY, true);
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
    // `G` then `O` (UI-32).
    let letter = match &ev.key {
        Key::Text(t) if !ev.mods.shift => t.to_lowercase(),
        _ => String::new(),
    };
    let chord = s.outputs.chord_until.take().is_some_and(|until| s.now < until);
    if letter == "g" {
        s.outputs.chord_until = Some(s.now.plus(1_500));
        return true;
    }
    if chord && letter == "o" {
        if s.outputs.open { outputs::close(s) } else { outputs::open(s, None) }
        return true;
    }
    // Only what is always safe works while the Outputs screen covers the desk.
    if s.outputs.open && !matches!(letter.as_str(), "l" | "b" | "c") {
        return false;
    }
    // A focused control keeps the keys it uses itself: Space, Enter and the arrows (CTL §2).
    let on_control = tx.focused().is_some();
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
