//! The Themes screen, driven as an operator would, with everything that leaves it recorded.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rhema_core::{Effect, ProgramState};
use rhema_output::{AlphaMode, OutputConfig, OutputId, OutputService, ServiceOptions};
use rhema_program::Theme;
use rhema_program::theme::{CLASSIC_DARK, LayoutKind, Transition};
use rhema_ui::themes::{self, Ask, Page, Part, Sample, ThemesChanged};
use rhema_ui::{AppState, EffectSink, Product};
use rune::{Key, KeyEvent, Mods, Runtime};

use super::home::until;
use super::{click, desk, press, settle, text_key};

/// Everything that would reach the outputs.
#[derive(Default)]
struct Sent {
    renders: Vec<std::sync::Arc<ProgramState>>,
    main: Vec<String>,
    changes: Vec<ThemesChanged>,
}

struct Tap(Rc<RefCell<Sent>>);
impl EffectSink for Tap {
    fn run(&mut self, effects: Vec<Effect>) {
        let mut s = self.0.borrow_mut();
        for e in effects {
            match e {
                Effect::Render(p) => s.renders.push(p),
                Effect::MainTheme(n) => s.main.push(n.to_string()),
                _ => {}
            }
        }
    }
    fn themes_changed(&mut self, c: ThemesChanged) {
        self.0.borrow_mut().changes.push(c);
    }
}

impl Sent {
    fn counts(&self) -> (usize, usize, usize) {
        (self.renders.len(), self.main.len(), self.changes.len())
    }
}

fn tapped() -> (Runtime<AppState>, Rc<RefCell<Sent>>) {
    let mut rt = desk(true);
    let sent = Rc::new(RefCell::new(Sent::default()));
    rt.state.services.effects = Box::new(Tap(sent.clone()));
    click(&mut rt, "themes");
    assert_eq!(rt.state.themes.page, Page::Gallery);
    (rt, sent)
}

fn id(rt: &Runtime<AppState>, name: &str) -> String {
    rt.state.services.themes.all().iter().find(|t| t.name == name).unwrap_or_else(|| panic!("no theme {name}")).id.clone()
}

fn names(rt: &Runtime<AppState>) -> Vec<String> {
    rt.state.services.themes.all().iter().map(|t| t.name.clone()).collect()
}

fn open(rt: &mut Runtime<AppState>, name: &str) {
    let id = id(rt, name);
    click(rt, &format!("theme-{id}"));
    click(rt, "theme-edit");
    assert_eq!(rt.state.themes.page, Page::Builder);
}

fn draft(rt: &Runtime<AppState>) -> Theme {
    (**rt.state.themes.builder.as_ref().expect("builder open").draft()).clone()
}

fn drag(rt: &mut Runtime<AppState>, key: &str, dx: f32, dy: f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} not on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for i in 1..=8 {
        let k = i as f32 / 8.0;
        rt.pointer_move(x + dx * k, y + dy * k);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + dx, y + dy);
    settle(rt);
}

fn chord(rt: &mut Runtime<AppState>, c: char, shift: bool) {
    rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, shift, ..Mods::NONE } });
    settle(rt);
}

#[test]
fn a_draft_never_reaches_an_output_until_it_is_saved() {
    let (mut rt, sent) = tapped();
    open(&mut rt, "Sunday Morning");
    let start = sent.borrow().counts();
    let before = rt.state.core.program();
    drag(&mut rt, "canvas-verse", 60.0, 30.0);
    drag(&mut rt, "handle-22", -80.0, -40.0);
    drag(&mut rt, "slider-verse-size", 20.0, 0.0);
    click(&mut rt, "part-background");
    click(&mut rt, "background-color");
    click(&mut rt, "sample-long");
    chord(&mut rt, 'z', false);
    assert!(rt.state.themes.builder.as_ref().unwrap().is_dirty());
    assert_eq!(sent.borrow().counts(), start, "nothing leaves the builder");
    assert_eq!(rt.state.core.program(), before);

    let want = draft(&rt);
    click(&mut rt, "theme-save");
    let s = sent.borrow();
    assert_eq!(s.changes.len(), start.2 + 1, "one save is one change");
    assert_eq!((s.renders.len(), s.main.len()), (start.0, start.1), "the outputs redraw by themselves");
    let kept = s.changes.last().unwrap().themes.iter().find(|t| t.name == "Sunday Morning").unwrap().clone();
    assert_eq!(kept.rev, want.rev + 1);
    assert_eq!(Theme { rev: want.rev, ..(*kept).clone() }, want);
    assert!(!rt.state.themes.builder.as_ref().unwrap().is_dirty());
}

/// The same, all the way through the real output service.
#[test]
fn saving_redraws_a_live_output_once() {
    struct Real(Rc<OutputService>);
    impl EffectSink for Real {
        fn run(&mut self, effects: Vec<Effect>) {
            for e in effects {
                if let Effect::Render(p) = e {
                    self.0.submit(p);
                }
            }
        }
        fn themes_changed(&mut self, c: ThemesChanged) {
            for (asset, pixels) in c.images {
                self.0.set_image(asset, pixels);
            }
            self.0.set_themes(c.themes.iter().map(|t| (**t).clone()));
        }
    }
    let renders_settled = |svc: &OutputService, want: u64| {
        let end = Instant::now() + Duration::from_secs(20);
        while svc.compositor().renders < want && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(300));
        svc.compositor().renders
    };

    let (mut rt, _) = tapped();
    let svc = Rc::new(OutputService::start(ServiceOptions::default()).unwrap());
    rt.state.services.effects = Box::new(Real(svc.clone()));
    rt.update(|s, _| themes::publish(s, None));
    let main = id(&rt, "Sunday Morning");
    svc.configure(OutputId(1), OutputConfig { theme: main, ..OutputConfig::tap(320, 180, AlphaMode::None) }).unwrap();
    svc.submit(rt.state.core.program());
    let first = renders_settled(&svc, 1);
    let picture = svc.latest_frame(OutputId(1)).expect("on air");

    open(&mut rt, "Sunday Morning");
    drag(&mut rt, "canvas-verse", 0.0, 120.0);
    assert_eq!(renders_settled(&svc, first + 1).min(first), first);
    assert_eq!(svc.compositor().renders, first, "the draft is never drawn on an output");
    click(&mut rt, "theme-save");
    assert_eq!(renders_settled(&svc, first + 1), first + 1, "exactly one new picture");
    let now = svc.latest_frame(OutputId(1)).expect("on air");
    assert!(now.pixels != picture.pixels);
    assert_eq!(now.present_rev, picture.present_rev, "the verse on air is untouched");
}

#[test]
fn undo_redo_and_discard() {
    let (mut rt, sent) = tapped();
    open(&mut rt, "Easter");
    let start = sent.borrow().counts();
    let opened = draft(&rt);
    drag(&mut rt, "canvas-verse", 40.0, 40.0);
    let moved = draft(&rt);
    assert!(matches!(moved.layout, LayoutKind::Free(_)), "dragging places parts by hand");
    drag(&mut rt, "slider-verse-weight", -50.0, 0.0);
    let thin = draft(&rt);
    assert_ne!(thin.primary.weight, moved.primary.weight);
    chord(&mut rt, 'z', false);
    assert_eq!(draft(&rt), moved, "a whole drag is one step");
    chord(&mut rt, 'z', false);
    assert_eq!(draft(&rt), opened);
    chord(&mut rt, 'z', true);
    click(&mut rt, "theme-redo");
    assert_eq!(draft(&rt), thin);
    click(&mut rt, "theme-discard");
    assert_eq!(draft(&rt), opened);
    assert!(!rt.state.themes.builder.as_ref().unwrap().is_dirty());
    assert_eq!(sent.borrow().counts(), start);
}

#[test]
fn drags_stay_in_the_frame_and_a_click_moves_nothing() {
    let (mut rt, _) = tapped();
    open(&mut rt, "Youth");
    let before = draft(&rt);
    click(&mut rt, "canvas-reference");
    assert_eq!(rt.state.themes.builder.as_ref().unwrap().part, Part::Reference);
    assert_eq!(draft(&rt), before);
    for (key, dx, dy) in [
        ("canvas-reference", -3000.0, -3000.0),
        ("handle-22", 3000.0, 3000.0),
        ("handle-00", 3000.0, 3000.0),
        ("canvas-verse", 3000.0, 900.0),
        ("handle-22", -3000.0, -3000.0),
    ] {
        drag(&mut rt, key, dx, dy);
        let LayoutKind::Free(b) = draft(&rt).layout else { panic!("placed by hand") };
        for r in [b.text_box, b.reference, b.verse] {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= 1.0001 && r.y + r.h <= 1.0001 && r.w > 0.04 && r.h > 0.03, "{key}: {r:?}");
        }
    }
}

#[test]
fn editing_a_built_in_makes_a_copy() {
    let (mut rt, sent) = tapped();
    let classic = id(&rt, "Classic Dark");
    rt.update(|s, _| themes::use_on_main(s, CLASSIC_DARK));
    let n = names(&rt).len();
    open(&mut rt, "Classic Dark");
    assert_eq!(names(&rt).len(), n, "nothing is made until Save");
    drag(&mut rt, "slider-verse-size", 30.0, 0.0);
    click(&mut rt, "theme-save");
    assert_eq!(names(&rt).len(), n + 1);
    let copy = id(&rt, "Classic Dark (Custom)");
    assert_eq!(*themes::find(&rt.state, &classic).unwrap(), Theme::classic_dark());
    // The main output used the built-in, so it follows to the copy.
    assert_eq!(themes::main_theme_id(&rt.state), copy);
    assert_eq!(sent.borrow().changes.last().unwrap().moved, Some((classic, copy)));
    assert_eq!(sent.borrow().main.last().map(String::as_str), Some("Classic Dark (Custom)"));
}

#[test]
fn deleting_a_theme_in_use_asks_and_names_the_outputs() {
    let (mut rt, sent) = tapped();
    let stream = id(&rt, "Stream");
    click(&mut rt, &format!("theme-{stream}"));
    click(&mut rt, "theme-delete");
    assert!(matches!(rt.state.themes.ask, Some(Ask::Delete { .. })));
    assert_eq!(themes::used_by(&rt.state, &stream), ["Livestream (Bible)"]);
    click(&mut rt, "ask-cancel");
    assert!(names(&rt).contains(&"Stream".to_owned()));

    click(&mut rt, "theme-delete");
    let lower = id(&rt, "Lower Thirds");
    click(&mut rt, &format!("ask-use-{lower}"));
    click(&mut rt, "ask-delete");
    assert!(!names(&rt).contains(&"Stream".to_owned()));
    assert_eq!(sent.borrow().changes.last().unwrap().moved, Some((stream, lower.clone())));
    assert_eq!(themes::used_by(&rt.state, &lower), ["Livestream (Bible)"]);

    // Built-ins can't be deleted at all.
    rt.update(|s, _| themes::ask_delete(s, CLASSIC_DARK));
    assert_eq!(rt.state.themes.ask, None);
}

#[test]
fn deleting_the_main_theme_moves_the_main_output() {
    let (mut rt, sent) = tapped();
    let main = id(&rt, "Sunday Morning");
    assert_eq!(themes::main_theme_id(&rt.state), main);
    click(&mut rt, "theme-delete");
    click(&mut rt, "ask-delete");
    assert_eq!(themes::main_theme_id(&rt.state), CLASSIC_DARK);
    assert_eq!(sent.borrow().main, ["Classic Dark"]);
}

#[test]
fn renaming_keeps_the_main_output_on_the_theme() {
    let (mut rt, _) = tapped();
    let main = id(&rt, "Sunday Morning");
    click(&mut rt, "theme-rename-open");
    text_key(&mut rt, "First Service");
    press(&mut rt, Key::Enter, false);
    assert_eq!(id(&rt, "First Service"), main);
    assert_eq!(themes::main_theme_id(&rt.state), main);
}

#[test]
fn leaving_with_unsaved_edits_asks_first() {
    let (mut rt, sent) = tapped();
    open(&mut rt, "Easter");
    drag(&mut rt, "canvas-verse", 30.0, 30.0);
    let start = sent.borrow().counts();
    for key in ["theme-back", "themes", "product-songs"] {
        click(&mut rt, key);
        assert!(matches!(rt.state.themes.ask, Some(Ask::Leave(_))), "{key}");
        click(&mut rt, "ask-cancel");
        assert_eq!(rt.state.themes.page, Page::Builder);
    }
    click(&mut rt, "product-songs");
    click(&mut rt, "ask-discard");
    assert_eq!((rt.state.themes.page, rt.state.ui.product), (Page::Closed, Product::Songs));
    assert_eq!(sent.borrow().counts(), start);

    // Without edits it just goes.
    click(&mut rt, "themes");
    open(&mut rt, "Easter");
    click(&mut rt, "theme-back");
    assert_eq!((rt.state.themes.page, rt.state.themes.ask.clone()), (Page::Gallery, None));
}

#[test]
fn desk_keys_cannot_change_the_screen_from_here() {
    let (mut rt, sent) = tapped();
    open(&mut rt, "Easter");
    let live = rt.state.core.live.clone();
    let start = sent.borrow().counts();
    for k in [Key::Right, Key::Left, Key::Enter, Key::Up] {
        press(&mut rt, k, false);
    }
    for t in [" ", "1", "q", "]", "}"] {
        text_key(&mut rt, t);
    }
    assert_eq!(rt.state.core.live, live);
    assert_eq!(sent.borrow().renders.len(), start.0);
    // The arrows moved the selected part instead.
    assert!(matches!(draft(&rt).layout, LayoutKind::Free(_)));
    click(&mut rt, "theme-discard");
    press(&mut rt, Key::Escape, false);
    press(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.themes.page, Page::Closed);
    assert_eq!(rt.state.core.live, live, "Escape closes Themes without clearing the screen");
    // Clear must always work.
    click(&mut rt, "themes");
    text_key(&mut rt, "c");
    assert_ne!(rt.state.core.live, live);
}

#[test]
fn a_typed_value_is_one_edit() {
    let (mut rt, _) = tapped();
    open(&mut rt, "Easter");
    let was = draft(&rt).primary.size;
    click(&mut rt, "value-verse-size");
    text_key(&mut rt, "64");
    press(&mut rt, Key::Enter, false);
    assert_eq!(draft(&rt).primary.size, 64.0);
    click(&mut rt, "value-verse-size");
    text_key(&mut rt, "nonsense");
    press(&mut rt, Key::Enter, false);
    assert_eq!(draft(&rt).primary.size, 64.0, "words are not a size");
    chord(&mut rt, 'z', false);
    assert_eq!(draft(&rt).primary.size, was);
}

#[test]
fn a_theme_can_fade_and_keeps_it() {
    let (mut rt, sent) = tapped();
    open(&mut rt, "Sunday Morning");
    assert_eq!(draft(&rt).transition, Transition::Cut, "nothing fades until it is asked to");
    click(&mut rt, "part-layout");
    let down = |rt: &mut Runtime<AppState>| {
        let (x, y) = rt.find("value-floor").unwrap();
        rt.wheel(x, y, -600.0);
        settle(rt);
    };
    down(&mut rt);
    assert!(rt.find("slider-fade-length").is_none(), "a cut has no length");
    click(&mut rt, "change-fade");
    assert_eq!(draft(&rt).transition, Transition::Fade { ms: 300 });
    down(&mut rt);
    click(&mut rt, "value-fade-length");
    text_key(&mut rt, "0.75");
    press(&mut rt, Key::Enter, false);
    assert_eq!(draft(&rt).transition, Transition::Fade { ms: 750 });
    // Pressing the choice already made keeps the length.
    click(&mut rt, "change-fade");
    drag(&mut rt, "slider-fade-length", 400.0, 0.0);
    assert_eq!(draft(&rt).transition, Transition::Fade { ms: 1000 }, "a second at most");
    click(&mut rt, "theme-save");
    let kept = |t: &Theme| t.name == "Sunday Morning" && t.transition == Transition::Fade { ms: 1000 };
    assert!(sent.borrow().changes.last().unwrap().themes.iter().any(|t| kept(t)), "the outputs are told");
    assert!(rt.state.services.themes.all().iter().any(|t| kept(t)));
    click(&mut rt, "change-cut");
    assert_eq!(draft(&rt).transition, Transition::Cut);
    chord(&mut rt, 'z', false);
    assert_eq!(draft(&rt).transition, Transition::Fade { ms: 1000 });
}

#[test]
fn samples_show_paging_and_the_second_language() {
    let (mut rt, _) = tapped();
    open(&mut rt, "Youth");
    click(&mut rt, "sample-long");
    click(&mut rt, "sample-page-next");
    assert_eq!(rt.state.themes.builder.as_ref().unwrap().page, 1);
    click(&mut rt, "part-second");
    assert_eq!(rt.state.themes.builder.as_ref().unwrap().sample, Sample::Two);
    drag(&mut rt, "canvas-second", 30.0, 10.0);
    let LayoutKind::Free(b) = draft(&rt).layout else { panic!("placed by hand") };
    assert!(b.second.is_some(), "it has a box of its own now");
}

#[test]
fn a_bad_theme_file_gives_a_plain_message() {
    let (mut rt, sent) = tapped();
    let start = sent.borrow().counts();
    let before = names(&rt);
    rt.update(|s, _| themes::import_file(s, std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))));
    until(&mut rt, "the message", |s| s.ui.toast.is_some());
    assert_eq!(rt.state.ui.toast.as_ref().map(|t| t.text.as_str()), Some("This isn't a Rhema theme file."));
    assert_eq!((names(&rt), sent.borrow().counts()), (before, start));
}
