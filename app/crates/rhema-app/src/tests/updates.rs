//! A newer Rhema: offered once, put in place by the operator, and never during a service.

use std::cell::RefCell;
use std::rc::Rc;

use rhema_core::Effect;
use rhema_ui::update::{Stage, UpdateRequest, receive};
use rhema_ui::{AppState, EffectSink};
use rune::Runtime;

use super::{click, settle};

type Asked = Rc<RefCell<Vec<UpdateRequest>>>;

struct Recorder(Asked);

impl EffectSink for Recorder {
    fn run(&mut self, _: Vec<Effect>) {}
    fn update_app(&mut self, r: UpdateRequest) {
        self.0.borrow_mut().push(r);
    }
}

fn desk() -> (Runtime<AppState>, Asked) {
    let asked = Asked::default();
    let mut rt = super::desk(false);
    let sink = asked.clone();
    rt.update(move |s, _| {
        s.services.effects = Box::new(Recorder(sink));
        s.ui.toast = None; // without the full Bible file there is one about that
    });
    settle(&mut rt);
    (rt, asked)
}

fn has_button(rt: &Runtime<AppState>) -> bool {
    rt.find("app-update").is_some()
}

#[test]
fn a_new_version_is_offered_once_and_put_in_place_by_one_click() {
    let (mut rt, asked) = desk();
    assert!(!has_button(&rt), "nothing about updates until there is one");
    rt.update(|s, _| receive(s, Stage::Ready("0.5.0".into())));
    settle(&mut rt);
    assert!(has_button(&rt));
    assert!(rt.state.ui.toast.as_ref().unwrap().text.contains("0.5.0"));
    rt.update(|s, _| s.ui.toast = None);
    settle(&mut rt);
    assert!(rt.state.ui.toast.is_none(), "said only once");
    click(&mut rt, "app-update");
    assert_eq!(*asked.borrow(), [UpdateRequest::Install]);
    assert_eq!(rt.state.update.stage, Stage::Restarting);
    assert!(!has_button(&rt), "it can't be pressed twice");
    // It did not work: the operator is told, and may look again.
    rt.update(|s, _| receive(s, Stage::Failed("It could not be updated.".into())));
    settle(&mut rt);
    assert_eq!(rt.state.ui.toast.as_ref().unwrap().text, "It could not be updated.");
    rt.update(|s, _| rhema_ui::update::look(s));
    assert_eq!(asked.borrow().last(), Some(&UpdateRequest::Look));
}

#[test]
fn a_service_is_never_interrupted() {
    let (mut rt, asked) = desk();
    rt.update(|s, _| receive(s, Stage::Rest));
    settle(&mut rt);
    rt.update(|s, _| s.core.on_air = true);
    settle(&mut rt);
    assert_eq!(*asked.borrow(), [UpdateRequest::Quiet(true)], "nothing is looked for while live");
    rt.update(|s, _| receive(s, Stage::Ready("0.5.0".into())));
    settle(&mut rt);
    assert!(!has_button(&rt));
    assert!(rt.state.ui.toast.is_none(), "no news during a service");
    // Settings still has a button: it says why not.
    rt.update(|s, _| rhema_ui::update::install(s));
    assert_eq!(rt.state.update.stage, Stage::Ready("0.5.0".into()));
    assert!(rt.state.ui.toast.as_ref().unwrap().text.contains("live"));
    rt.update(|s, _| {
        s.ui.toast = None;
        s.core.on_air = false;
    });
    settle(&mut rt);
    assert!(has_button(&rt));
    assert_eq!(*asked.borrow(), [UpdateRequest::Quiet(true), UpdateRequest::Quiet(false)]);
}
