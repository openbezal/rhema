//! Which keys act, and when (07-control §2, CTL-14).

use rhema_core::Core;
use rune::{PhysicalInput, PhysicalKeyCode};

use super::*;

/// The OS repeating a held key.
fn repeat(rt: &mut Runtime<AppState>, code: PhysicalKeyCode, key: Key, shift: bool) {
    let mods = Mods { shift, ..Mods::NONE };
    let ev = PhysicalInput::Key {
        key: code,
        mods,
        pressed: true,
        repeat: true,
        text: None,
        consumed_mods: Default::default(),
    };
    rt.physical_key_input(ev, KeyEvent { key, mods }, None);
    settle(rt);
}

fn chord(rt: &mut Runtime<AppState>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

fn text(t: &str) -> Key {
    Key::Text(t.into())
}

/// Everything a stray key could change, ignoring the clock.
fn desk_state(c: &Core) -> impl PartialEq + std::fmt::Debug + use<> {
    (c.live.clone(), c.on_air, c.black, c.preview, c.queue.clone(), c.auto, c.follow, c.listening)
}

const VERBS: &[(&str, bool)] = &[
    ("l", false), ("b", false), ("c", false), ("q", false), ("f", false), ("A", true), ("s", false),
    ("1", false), ("@", true), ("]", false), ("[", false), ("}", true), ("{", true), (" ", false),
];
const PLAIN: [Key; 5] = [Key::Enter, Key::Left, Key::Right, Key::Up, Key::Down];

#[test]
fn open_menus_and_dialogs_stop_every_single_key() {
    for open in ["picker", "help", "confirm"] {
        let mut rt = desk(true);
        rt.update(move |s, _| match open {
            "picker" => s.ui.picker_open = true,
            "help" => s.ui.help_open = true,
            _ => {
                s.ui.confirm = Some(rhema_ui::Confirm {
                    question: "Sure?".into(),
                    action: rhema_core::Action::LiveSet(true),
                })
            }
        });
        settle(&mut rt);
        let before = desk_state(&rt.state.core);
        for (k, shift) in VERBS {
            press(&mut rt, text(k), *shift);
            assert_eq!(desk_state(&rt.state.core), before, "{k:?} with the {open} open");
        }
        for k in PLAIN.iter().filter(|k| open != "confirm" || **k != Key::Enter) {
            press(&mut rt, k.clone(), false);
            assert_eq!(desk_state(&rt.state.core), before, "{k:?} with the {open} open");
        }
    }
}

#[test]
fn question_mark_closes_the_sheet_it_opened() {
    let mut rt = desk(true);
    press(&mut rt, text("?"), true);
    assert!(rt.state.ui.help_open);
    press(&mut rt, text("?"), true);
    assert!(!rt.state.ui.help_open);
}

#[test]
fn a_focused_control_keeps_its_own_keys() {
    let mut rt = desk(true);
    rt.update(|_, tx| tx.focus("follow", true));
    settle(&mut rt);
    let (live, preview) = (rt.state.core.live.clone(), rt.state.core.preview);
    for k in [Key::Left, Key::Right, Key::Up, Key::Down] {
        press(&mut rt, k, false);
    }
    assert_eq!((&rt.state.core.live, rt.state.core.preview), (&live, preview));
    text_key(&mut rt, " ");
    assert!(rt.state.core.follow, "Space works the focused switch");
    assert_eq!(rt.state.core.live, live, "and does not also step the verse");
    text_key(&mut rt, "b");
    assert!(rt.state.core.black, "letters the control has no use for still work");
}

#[test]
fn modifier_chords_are_not_single_keys() {
    let mut rt = desk(true);
    let before = desk_state(&rt.state.core);
    let mods = [Mods::CMD, Mods::CTRL, Mods::ALT, Mods::LOGO, Mods::CTRL.union(Mods::CMD)];
    for m in mods {
        for (k, shift) in VERBS.iter().filter(|(k, _)| !["[", "]", "{", "}"].contains(k)) {
            chord(&mut rt, text(k), Mods { shift: *shift, ..m });
        }
        for k in PLAIN {
            chord(&mut rt, k, m);
        }
    }
    chord(&mut rt, Key::Command('c'), Mods::CMD);
    assert_eq!(desk_state(&rt.state.core), before);
    // Brackets typed with Option or AltGr, as on a German keyboard.
    chord(&mut rt, text("]"), Mods::ALT);
    assert_eq!(rt.state.core.live_passage(), Some(rt.state.core.queue[0].passage));
}

#[test]
fn holding_a_toggle_key_switches_it_once() {
    use PhysicalKeyCode::*;
    let mut rt = desk(true);
    let flags = |c: &Core| [c.on_air, c.black, c.auto, c.follow, c.listening];
    let mut want = flags(&rt.state.core);
    for (i, (code, k, shift)) in
        [(KeyL, "l", false), (KeyB, "b", false), (KeyA, "A", true), (KeyF, "f", false), (KeyS, "s", false)]
            .into_iter()
            .enumerate()
    {
        press(&mut rt, text(k), shift);
        for _ in 0..3 {
            repeat(&mut rt, code, text(k), shift);
        }
        want[i] = !want[i];
        assert_eq!(flags(&rt.state.core), want, "holding {k}");
    }
    // Arrows keep stepping while held.
    let from = rt.state.core.preview.unwrap().start;
    press(&mut rt, Key::Down, false);
    repeat(&mut rt, ArrowDown, Key::Down, false);
    assert_eq!(rt.state.core.preview.unwrap().start, from + 2);
}

#[test]
fn holding_escape_closes_one_layer_only() {
    let mut rt = desk(true);
    rt.state.ui.help_open = true;
    settle(&mut rt);
    press(&mut rt, Key::Escape, false);
    repeat(&mut rt, PhysicalKeyCode::Escape, Key::Escape, false);
    assert!(!rt.state.ui.help_open);
    assert!(rt.state.core.live_passage().is_some(), "the screen was not cleared");
}

#[test]
fn a_card_arriving_just_before_the_key_does_not_change_the_verse_shown() {
    let mut rt = desk(true);
    hear_direct(&mut rt, v(45, 8, 1));
    assert_eq!(rt.state.core.feeds.direct[0].passage, v(45, 8, 1));
    text_key(&mut rt, "2");
    assert_eq!(rt.state.core.live_passage(), Some(v(43, 3, 16)), "still the 2nd card the operator read");
    // Once the new card has had time to be read, the numbers follow the screen.
    wait(&mut rt, 1.0);
    text_key(&mut rt, "1");
    assert_eq!(rt.state.core.live_passage(), Some(v(45, 8, 1)));
}

#[test]
fn a_paraphrase_batch_just_before_the_key_does_not_change_the_verse_shown() {
    let mut rt = desk(true);
    hear_paraphrases(&mut rt, &[v(43, 3, 17), v(43, 3, 18)]);
    press(&mut rt, text("!"), true);
    assert_eq!(rt.state.core.live_passage(), Some(v(19, 23, 1)));
}

#[test]
fn unshifted_symbols_are_not_paraphrase_numbers() {
    // The unshifted 1 key on a French keyboard types "&", which is Shift+7 on a US one.
    let mut rt = desk(true);
    let batch: Vec<Passage> = (11..=18).map(|n| v(1, 1, n)).collect();
    hear_paraphrases(&mut rt, &batch);
    wait(&mut rt, 1.0);
    press(&mut rt, text("&"), false);
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 9)));
}

#[test]
fn a_refused_start_tells_the_operator_why() {
    let mut rt = desk(true);
    press(&mut rt, text("s"), false);
    feed(&mut rt, Input::ListenBlocked(Some("Add a Deepgram key in Settings".into())));
    press(&mut rt, text("s"), false);
    assert!(!rt.state.core.listening);
    assert_eq!(rt.state.ui.toast.as_ref().unwrap().text, "Add a Deepgram key in Settings");
}
