use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rhema_core::{Core, OutputKind, PassageRef, TranslationCode};

use super::*;
use crate::{BibleView, EffectSink, Services};

struct NoBible;
impl rhema_core::VerseLookup for NoBible {
    fn text(&self, _: &TranslationCode, _: PassageRef) -> Option<Arc<str>> {
        Some("words".into())
    }
    fn max_verse(&self, _: u8, _: u16) -> Option<u16> {
        Some(30)
    }
    fn has_translation(&self, _: &TranslationCode) -> bool {
        true
    }
}
impl BibleView for NoBible {
    fn translations(&self) -> Vec<TranslationCode> {
        vec![]
    }
    fn keyword_search(&self, _: &TranslationCode, _: &str, _: usize) -> Vec<PassageRef> {
        vec![]
    }
}
struct NoEffects;
impl EffectSink for NoEffects {
    fn run(&mut self, _: Vec<rhema_core::Effect>) {}
}

/// Settings applied, news to hand out, and Previews asked for.
type Calls = (Vec<OutputSettings>, Vec<OutputEvent>, Vec<Arc<ProgramState>>);

/// Records the settings it is given, and hands out queued news.
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Calls>>);
impl OutputsControl for Fake {
    fn apply(&mut self, s: &OutputSettings) {
        self.0.borrow_mut().0.push(s.clone());
    }
    fn retry(&mut self, _: Option<OutputId>) {}
    fn preview(&mut self, p: Arc<ProgramState>) {
        self.0.borrow_mut().2.push(p);
    }
    fn parts(&self, _: &[OutputId]) -> (PresentRev, Parts) {
        (PresentRev(0), Parts::default())
    }
    fn preview_parts(&self, _: &[OutputId]) -> Parts {
        Parts::default()
    }
    fn poll(&mut self) -> Vec<OutputEvent> {
        std::mem::take(&mut self.0.borrow_mut().1)
    }
}

fn app() -> (AppState, Fake) {
    let mut s = AppState::new(Core::new(TranslationCode::new("KJV").unwrap()), Services { bible: Arc::new(NoBible), effects: Box::new(NoEffects), themes: Box::new(crate::themes::BuiltinsOnly) });
    let fake = Fake::default();
    s.outputs.control = Some(Box::new(fake.clone()));
    (s, fake)
}

fn live(s: &mut AppState, ids: &[OutputId]) {
    let r = ids.iter().map(|id| (*id, OutputReport { state: OutputState::Live, ..OutputReport::default() })).collect();
    event(s, OutputEvent::Status(r));
}

fn screen(name: &str, has_desk: bool) -> DisplayChoice {
    DisplayChoice { key: DisplayKey { name: Some(name.into()), size: (1920, 1080), ..DisplayKey::default() }, label: name.into(), has_desk }
}

#[test]
fn turning_off_a_running_output_asks_first() {
    let (mut s, fake) = app();
    add(&mut s, OutputKind::Ndi);
    let id = s.outputs.selected.unwrap();
    set_enabled(&mut s, id, true);
    assert!(s.outputs.ask.is_none(), "turning one on interrupts nobody");
    live(&mut s, &[id]);
    set_enabled(&mut s, id, false);
    let ask = s.outputs.ask.clone().unwrap();
    assert_eq!((ask.keep, ask.go), ("Keep output", "Stop output"));
    let calls = fake.0.borrow().0.len();
    answer(&mut s, false);
    assert!(s.outputs.settings.get(id).unwrap().enabled, "Keep changes nothing");
    assert_eq!(fake.0.borrow().0.len(), calls);
    set_enabled(&mut s, id, false);
    answer(&mut s, true);
    assert!(!s.outputs.settings.get(id).unwrap().enabled);
    // Removing one that is off needs no question.
    remove(&mut s, id);
    assert!(s.outputs.ask.is_none() && s.outputs.settings.get(id).is_none());
    remove(&mut s, OutputId(1));
    assert!(s.ui.toast.as_ref().unwrap().text.contains("main output"), "the main output stays");
}

#[test]
fn an_output_that_has_not_reported_yet_counts_as_seen() {
    let (mut s, _) = app();
    add(&mut s, OutputKind::Ndi);
    let id = s.outputs.selected.unwrap();
    set_enabled(&mut s, id, true);
    set_enabled(&mut s, id, false);
    assert!(s.outputs.ask.is_some());
}

#[test]
fn edits_wait_for_save_and_a_theme_change_does_not_restart() {
    let (mut s, fake) = app();
    add(&mut s, OutputKind::Ndi);
    let id = s.outputs.selected.unwrap();
    set_enabled(&mut s, id, true);
    live(&mut s, &[id]);
    edit(&mut s, |e| e.theme = "builtin.lower-thirds".into());
    assert!(s.outputs.is_edited(id));
    assert_ne!(fake.0.borrow().0.last().unwrap().get(id).unwrap().theme, "builtin.lower-thirds");
    // Looking at another output keeps the edit.
    select(&mut s, OutputId(1));
    select(&mut s, id);
    assert_eq!(s.outputs.editing().unwrap().theme, "builtin.lower-thirds");
    save(&mut s);
    assert!(s.outputs.ask.is_none(), "a theme changes while the output runs");
    assert_eq!(fake.0.borrow().0.last().unwrap().get(id).unwrap().theme, "builtin.lower-thirds");
    edit(&mut s, |e| e.fps = 60);
    save(&mut s);
    assert_eq!(s.outputs.ask.as_ref().unwrap().go, "Restart output");
    answer(&mut s, false);
    assert!(s.outputs.is_edited(id), "the edit is still there to change or cancel");
    cancel_edit(&mut s);
    assert_eq!(s.outputs.editing().unwrap().fps, 30);
    // A name another output has cannot be saved.
    s.outputs.name.text = "Main screen".into(); // typed
    save(&mut s);
    assert_ne!(s.outputs.settings.get(id).unwrap().name, "Main screen");
}

#[test]
fn covering_the_rhema_window_asks_and_shift_escape_brings_it_back() {
    let (mut s, _) = app();
    event(&mut s, OutputEvent::Displays(vec![screen("Built-in", true)]));
    let id = OutputId(1);
    select(&mut s, id);
    set_enabled(&mut s, id, true);
    assert!(s.outputs.settings.get(id).unwrap().display.is_none(), "the operator's own display is never picked for them");
    assert_eq!(s.outputs.status_line(id), "Starting…");
    choose_display(&mut s, 0);
    save(&mut s);
    assert_eq!(s.outputs.ask.as_ref().unwrap().title, "Cover the Rhema window?");
    answer(&mut s, true);
    assert!(s.outputs.settings.get(id).unwrap().display.is_some());
    assert!(uncover_desk(&mut s));
    assert!(!s.outputs.settings.get(id).unwrap().enabled);
    assert!(!uncover_desk(&mut s));
}

#[test]
fn a_new_screen_takes_the_only_free_display() {
    let (mut s, _) = app();
    event(&mut s, OutputEvent::Displays(vec![screen("Built-in", true), screen("HDMI", false)]));
    set_enabled(&mut s, OutputId(1), true);
    assert_eq!(s.outputs.settings.get(OutputId(1)).unwrap().display.as_ref().unwrap().name.as_deref(), Some("HDMI"));
    assert!(s.outputs.ask.is_none());
    add(&mut s, OutputKind::Display);
    assert!(s.outputs.editing().unwrap().display.is_none(), "HDMI is taken");
}

#[test]
fn changing_outputs_cancels_a_pending_go_live_question() {
    let (mut s, _) = app();
    crate::dispatch(&mut s, rhema_core::Action::LiveToggle, rhema_core::OperatorVia::Ui);
    assert!(s.ui.confirm.is_some(), "nobody can see an output");
    add(&mut s, OutputKind::Ndi);
    assert!(s.ui.confirm.is_none());
}

#[test]
fn preview_is_drawn_once_per_change_and_statuses_read_plainly() {
    let (mut s, fake) = app();
    poll(&mut s);
    poll(&mut s);
    assert_eq!(fake.0.borrow().2.len(), 1);
    s.core.preview = Some(rhema_core::Passage::verse(PassageRef::new(43, 3, 16).unwrap()));
    poll(&mut s);
    assert_eq!(fake.0.borrow().2.len(), 2);
    add(&mut s, OutputKind::Ndi);
    let id = s.outputs.selected.unwrap();
    assert_eq!(s.outputs.status_line(id), "Off");
    set_enabled(&mut s, id, true);
    for (state, receivers, want) in [
        (OutputState::Live, Some(0), "Sending · nobody is receiving"),
        (OutputState::Live, Some(2), "Sending · 2 receivers"),
        (OutputState::Error("NDI is not installed.".into()), None, "NDI is not installed."),
    ] {
        event(&mut s, OutputEvent::Status([(id, OutputReport { state, receivers, cut_off: false })].into()));
        assert_eq!(s.outputs.status_line(id), want);
    }
    assert!(s.outputs.needs_attention());
}
