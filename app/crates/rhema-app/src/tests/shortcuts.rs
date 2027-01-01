//! Settings > Shortcuts lists every key that does something, and nothing else.

use std::collections::BTreeSet;

use rhema_core::Passage;
use rhema_ui::keymap::{self, BUILDER, GROUPS};
use rhema_ui::settings::{Section, open};
use rhema_ui::{AppState, Product, songs, themes};
use rune::{Key, KeyEvent, Mods, Runtime, Tx};

use super::home::{Home, until};
use super::{click, hear_paraphrases, settle, v};

type Press = (Key, bool);

const ARROWS: [(&str, Key); 4] = [
    ("←", Key::Left),
    ("→", Key::Right),
    ("↑", Key::Up),
    ("↓", Key::Down),
];

/// What a label in the list asks the operator to press.
fn presses(label: &str) -> Vec<Press> {
    label.split("  ").flat_map(cap).collect()
}

fn cap(cap: &str) -> Vec<Press> {
    // Off a Mac the same keys are spelled out.
    let cap = &*cap
        .replace("Ctrl+Shift+", "⇧⌘")
        .replace("Ctrl+", "⌘")
        .replace("Shift+", "⇧")
        .replace("Shift +", "⇧ +");
    let typed = |t: &str, shift| (Key::Text(t.into()), shift);
    if let Some((_, key)) = ARROWS.iter().find(|(a, _)| *a == cap) {
        return vec![(key.clone(), false)];
    }
    match cap {
        "← → ↑ ↓" => return ARROWS.map(|(_, k)| (k, false)).into(),
        "⇧ + arrow" => return ARROWS.map(|(_, k)| (k, true)).into(),
        "1–9" => return (1..=9).map(|n| typed(&n.to_string(), false)).collect(),
        "⇧1–9" => return (1..=9).map(|n| typed(&n.to_string(), true)).collect(),
        "Enter" => return vec![(Key::Enter, false)],
        "Space" => return vec![typed(" ", false)],
        "Esc" => return vec![(Key::Escape, false)],
        "⇧Esc" => return vec![(Key::Escape, true)],
        _ => {}
    }
    let (shift, rest) = cap.strip_prefix('⇧').map_or((false, cap), |r| (true, r));
    let (chord, rest) = rest.strip_prefix('⌘').map_or((false, rest), |r| (true, r));
    let mut left = rest.to_lowercase().chars().collect::<Vec<_>>();
    let c = left
        .pop()
        .filter(|_| left.is_empty())
        .unwrap_or_else(|| panic!("what is {cap:?}?"));
    vec![if chord {
        (Key::Command(c), shift)
    } else {
        typed(&c.to_string(), shift || "{}?".contains(c))
    }]
}

/// Every key an operator could press by itself, with Shift, or with Command.
fn keyboard() -> Vec<Press> {
    let mut all: Vec<Press> = [Key::Enter, Key::Escape, Key::Tab, Key::Backspace]
        .into_iter()
        .map(|k| (k, false))
        .collect();
    all.push((Key::Escape, true));
    all.extend(
        ARROWS
            .iter()
            .flat_map(|(_, k)| [(k.clone(), false), (k.clone(), true)]),
    );
    for c in ('a'..='z').chain('0'..='9').chain(" -=[]\\;',./`".chars()) {
        all.push((Key::Text(c.to_string()), false));
        all.push((Key::Command(c), false));
    }
    all.push((Key::Command('z'), true));
    for c in ('a'..='z').chain('0'..='9').chain("{}?|:\"<>~_+".chars()) {
        all.push((Key::Text(c.to_string()), true));
    }
    all
}

/// Whether the app's own key handler takes the key. `start` puts the screen back first.
fn takes(
    rt: &mut Runtime<AppState>,
    (key, shift): &Press,
    start: fn(&mut AppState, &mut Tx),
) -> bool {
    rt.update(move |s, tx| {
        s.ui.settings.open = None;
        s.ui.help_open = false;
        s.ui.finder = None;
        s.ui.confirm = None;
        rhema_ui::outputs::close(s);
        if s.themes.builder.is_none() {
            s.themes.page = Default::default();
        }
        start(s, tx);
    });
    rt.frame(1.0 / 60.0);
    let ev = KeyEvent {
        key: key.clone(),
        mods: Mods {
            shift: *shift,
            cmd: matches!(key, Key::Command(_)),
            ..Mods::NONE
        },
    };
    let mut taken = false;
    // A new song puts the cursor in its words, where single keys are only letters.
    rt.update(|_, tx| tx.blur());
    rt.frame(1.0 / 60.0);
    rt.update(|s, tx| taken = keymap::on_key(s, &ev, tx));
    taken
}

fn name(p: &Press) -> String {
    format!("{}{:?}", if p.1 { "Shift " } else { "" }, p.0)
}

/// The keys `groups` list are the keys the app takes; `elsewhere` belong to another page and are left out.
fn same_keys(
    rt: &mut Runtime<AppState>,
    groups: &[&str],
    elsewhere: &str,
    start: fn(&mut AppState, &mut Tx),
) {
    let all = GROUPS.iter().chain([&BUILDER]);
    let listed: Vec<Press> = all
        .filter(|(t, _)| groups.contains(t))
        .flat_map(|(_, keys)| *keys)
        .flat_map(|(k, _)| presses(k))
        .collect();
    // Arrows step the same with Shift.
    let plain = |p: &Press| name(&(p.0.clone(), p.1 && !ARROWS.iter().any(|(_, a)| *a == p.0)));
    let listed: BTreeSet<String> = listed
        .iter()
        .map(plain)
        .collect();
    let elsewhere: BTreeSet<String> = elsewhere
        .split_whitespace()
        .flat_map(cap)
        .map(|p| name(&p))
        .collect();
    let taken: BTreeSet<String> = keyboard()
        .iter()
        .filter(|p| takes(rt, p, start))
        .map(plain)
        .collect();
    let taken: BTreeSet<String> = taken.difference(&elsewhere).cloned().collect();
    let listed: BTreeSet<String> = listed.difference(&elsewhere).cloned().collect();
    assert_eq!(
        listed.difference(&taken).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "listed, but does nothing"
    );
    assert_eq!(
        taken.difference(&listed).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "works, but is not listed"
    );
}

#[test]
fn the_shortcuts_page_is_never_blank() {
    let mut rt = super::desk(false);
    rt.update(|s, _| open(s, Section::Shortcuts));
    super::settle(&mut rt);
    assert!(rt.find("shortcuts-service").is_some());
    assert!(rt.find("shortcuts-rest").is_some());
}

#[test]
fn shortcuts_are_named_as_this_computers_keyboard_names_them() {
    let keys: Vec<&str> = GROUPS.iter().chain([&BUILDER]).flat_map(|(_, keys)| *keys).map(|(k, _)| *k).collect();
    let mac = keys.iter().any(|k| k.contains(['⌘', '⇧']));
    let other = keys.iter().any(|k| k.contains("Ctrl+") || k.contains("Shift+"));
    assert_eq!((mac, other), (cfg!(target_os = "macos"), !cfg!(target_os = "macos")), "{keys:?}");
}

#[test]
fn the_sheet_keeps_its_close_button_in_a_small_window() {
    let mut rt = crate::app(crate::Setup::default(), |_| None)
        .headless_runtime((1100.0, 700.0), rune::Env::new(true, 1.0));
    rt.update(|s, _| s.ui.help_open = true);
    settle(&mut rt);
    let all = rt.elements();
    let [_, y, _, h] = all
        .iter()
        .find(|e| e.key.as_deref() == Some("help"))
        .expect("the sheet is open")
        .rect;
    assert!(
        y >= 0.0 && y + h <= 700.0,
        "the sheet is from {y} to {}",
        y + h
    );
}

#[test]
fn the_page_shows_every_shortcut_without_scrolling() {
    let mut rt = super::desk(false);
    rt.update(|s, _| open(s, Section::Shortcuts));
    settle(&mut rt);
    let all = rt.elements();
    let find = |key: &str| {
        all.iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is not on the page"))
    };
    let panel = find("settings-panel").rect;
    for (title, keys) in GROUPS.iter().chain([&BUILDER]) {
        assert!(!keys.is_empty(), "{title}");
        for (k, what) in *keys {
            let [_, y, w, h] = find(&format!("shortcut-{title}-{k}")).rect;
            assert!(
                w > 0.0 && h > 0.0 && y >= panel[1] && y + h <= panel[1] + panel[3],
                "{title}: {k} is out of sight"
            );
            assert!(
                all.iter().any(|e| e.text.as_deref() == Some(*what)),
                "{what}"
            );
        }
    }
}

#[test]
fn the_bible_desk_has_the_keys_it_lists() {
    let mut rt = super::desk(true);
    hear_paraphrases(
        &mut rt,
        &(11..=19).map(|n| v(1, 1, n)).collect::<Vec<Passage>>(),
    );
    same_keys(
        &mut rt,
        &["On screen", "Preview and Queue", "Listening", "Rhema"],
        "",
        |s, _| s.ui.product = Product::Bible,
    );
}

#[test]
fn the_songs_desk_has_the_keys_it_lists() {
    let home = Home::new();
    let mut rt = home.launch();
    until(&mut rt, "songs", |s| s.songs.loaded);
    click(&mut rt, "product-songs");
    click(&mut rt, "paste-words");
    // Verses are not on this desk, so their own keys do nothing here.
    let verses = "{ } ⇧A ⇧1–9";
    same_keys(
        &mut rt,
        &["On screen", "Songs", "Listening", "Rhema"],
        verses,
        |s, tx| {
            if s.songs.editing().is_none() {
                songs::paste_words(s, tx);
            }
        },
    );
}

#[test]
fn o_and_t_go_to_their_pages_and_back() {
    let mut rt = super::desk(true);
    let live = (rt.state.core.live.clone(), rt.state.core.on_air, rt.state.core.preview);
    let at = |rt: &Runtime<AppState>| (rt.state.outputs.open, rt.state.themes.is_open());
    for (key, then) in [("o", (true, false)), ("o", (false, false)), ("t", (false, true)), ("t", (false, false)), ("o", (true, false)), ("t", (false, true))] {
        super::text_key(&mut rt, key);
        assert_eq!(at(&rt), then, "after {key}");
    }
    super::text_key(&mut rt, "o");
    assert!(rt.state.outputs.open, "from Themes to Outputs");
    assert_eq!((rt.state.core.live.clone(), rt.state.core.on_air, rt.state.core.preview), live);
}

#[test]
fn o_and_t_are_letters_while_typing() {
    let mut rt = super::desk(true);
    super::press(&mut rt, Key::Command('f'), false);
    super::text_key(&mut rt, "t");
    super::text_key(&mut rt, "o");
    assert!(!rt.state.outputs.open && !rt.state.themes.is_open());
}

#[test]
fn the_theme_builder_has_the_keys_it_lists() {
    let mut rt = super::desk(true);
    // These work on every page, and are listed with the page they belong to.
    let elsewhere = "L B C ? ⌘, ⌘K ⇧Esc";
    same_keys(&mut rt, &["Theme builder"], elsewhere, |s, _| {
        s.themes.ask = None;
        if s.themes.builder.is_none() {
            themes::create(s, false);
        }
    });
}
