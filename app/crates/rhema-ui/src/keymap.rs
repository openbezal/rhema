//! The window-wide keymap (07-control §2), installed with `App::on_key_capture`. Single-key verbs
//! never fire while a text field has focus; modifier chords (⌘K) work everywhere.

use rhema_core::{Action, OperatorVia};
use rune::{Key, KeyEvent, Tx};

use crate::feeds::Section;
use crate::{AppState, dispatch, escape};

/// Every binding, for the shortcut sheet and tooltips (UI-98).
pub const BINDINGS: &[(&str, &str)] = &[
    ("L", "LIVE on / off"),
    ("B", "Black"),
    ("C", "Clear"),
    ("Esc", "Close · clear field · Clear screen"),
    ("Enter", "Show Preview on screen"),
    ("Space  →", "Next verse on screen"),
    ("←", "Previous verse on screen"),
    ("↑  ↓", "Move Preview"),
    ("{  }", "Previous / next chapter on screen"),
    ("[  ]", "Previous / next in Queue"),
    ("1–9", "Show Nth direct reference"),
    ("⇧1–9", "Show Nth paraphrase"),
    ("Q", "Queue Preview"),
    ("⇧A", "Auto"),
    ("F", "Follow"),
    ("S", "Start / stop listening"),
    ("/  ⌘K", "Search the Bible"),
    ("?", "This sheet"),
];

/// Tooltip text with its shortcut: "Clear (C)".
pub fn tip(label: &str, key: &str) -> String {
    format!("{label} ({key})")
}

pub const SEARCH_KEY: &str = "bible-search";

/// `App::on_key_capture` handler. Returns true when the key was consumed.
pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let kb = OperatorVia::Keyboard;
    // Chords work everywhere, even in a field.
    if let Key::Command(c) = ev.key {
        if c == 'k' {
            tx.focus(SEARCH_KEY, true);
            return true;
        }
        return false;
    }
    if matches!(ev.key, Key::Escape) {
        escape(s, tx);
        return true;
    }
    if tx.text_focused() {
        return false;
    }
    if s.ui.confirm.is_some() {
        if matches!(ev.key, Key::Enter) {
            crate::confirm(s);
            return true;
        }
        return false;
    }
    // A focused button keeps its own Space/Enter activation (CTL §2).
    let on_control = tx.focused().is_some();
    let action = match &ev.key {
        Key::Enter if !on_control => Some(Action::PresentPreview),
        Key::Right => Some(Action::VerseNext),
        Key::Left => Some(Action::VersePrev),
        Key::Down => Some(Action::PreviewNext),
        Key::Up => Some(Action::PreviewPrev),
        Key::Text(t) => match (t.as_str(), ev.mods.shift) {
            (" ", _) if !on_control => Some(Action::VerseNext),
            ("l" | "L", false) => Some(Action::LiveToggle),
            ("b" | "B", false) => Some(Action::Black),
            ("c" | "C", false) => Some(Action::Clear),
            ("q" | "Q", false) => Some(Action::QueueAdd),
            ("f" | "F", false) => Some(Action::FollowToggle),
            ("a" | "A", true) => Some(Action::AutoToggle),
            ("]", _) => Some(Action::QueueNext),
            ("[", _) => Some(Action::QueuePrev),
            ("}", _) => Some(Action::ChapterNext),
            ("{", _) => Some(Action::ChapterPrev),
            ("s" | "S", false) => {
                toggle_listening(s);
                return true;
            }
            ("/", _) => {
                tx.focus(SEARCH_KEY, true);
                return true;
            }
            ("?", _) => {
                s.ui.help_open = !s.ui.help_open;
                return true;
            }
            (d, _) => {
                if let Some((n, shifted)) = digit(d, ev.mods.shift) {
                    present_nth(
                        s,
                        if shifted {
                            Section::Paraphrase
                        } else {
                            Section::Direct
                        },
                        n,
                    );
                    return true;
                }
                None
            }
        },
        _ => None,
    };
    match action {
        Some(a) => {
            dispatch(s, a, kb);
            true
        }
        None => false,
    }
}

/// `1`–`9` (and their shifted US-layout symbols) → (n, shifted).
fn digit(t: &str, shift: bool) -> Option<(usize, bool)> {
    const SHIFTED: [&str; 9] = ["!", "@", "#", "$", "%", "^", "&", "*", "("];
    let mut chars = t.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    if let Some(d) = c.to_digit(10).filter(|d| (1..=9).contains(d)) {
        return Some((d as usize, shift));
    }
    SHIFTED.iter().position(|s| *s == t).map(|i| (i + 1, true))
}

/// `present.detection(n)` / `present.paraphrase(n)`.
pub fn present_nth(s: &mut AppState, section: Section, n: usize) {
    let Some(d) = s.feeds.list(section).get(n.wrapping_sub(1)) else {
        return;
    };
    let p = d.passage;
    dispatch(s, Action::PresentPassage(p), OperatorVia::Keyboard);
}

/// `listen.toggle`. The STT service is not wired yet; the listening bar reflects the request.
pub fn toggle_listening(s: &mut AppState) {
    use crate::feeds::Listen;
    s.feeds.listen = match &s.feeds.listen {
        Listen::Listening { since }
        | Listen::QuietMic { since }
        | Listen::Reconnecting { since } => Listen::Stopped {
            secs: s.feeds.now - since,
        },
        Listen::Connecting => Listen::Idle,
        _ => Listen::Listening { since: s.feeds.now },
    };
}
