//! Full-screen windows: right display or none.

use super::*;

fn shown(d: &Desk) -> Vec<String> {
    d.room.0.borrow().windows.iter().filter(|w| w.shown && !w.closed).map(|w| w.on.name.clone().unwrap()).collect()
}

/// The displays changed: tell the app as Rune does.
fn plug(d: &mut Desk, displays: Vec<rhema_core::DisplayKey>) {
    d.room.0.borrow_mut().displays = displays;
    d.update(|s| s.outputs.control.as_mut().unwrap().displays_changed());
}

#[test]
fn unplugging_takes_the_window_down_and_it_returns_with_the_display() {
    let mut d = desk_with(with(vec![screen(1, "Main"), ndi(2, "Stream", theme::CLASSIC_DARK)]), true);
    d.until("it shows", |d| d.state(1) == OutputState::Live);
    assert_eq!(shown(&d), ["Projector"]);
    assert_eq!(d.room.0.borrow().windows[0].id, Some(OutputId(1)));
    d.on_air();
    d.act(Action::PresentPassage(john(16)));

    // The system moves windows of a lost display onto another one: ours must already be gone.
    plug(&mut d, vec![laptop()]);
    assert_eq!(shown(&d), [""; 0], "never on the operator's screen");
    assert!(d.toast().contains("“Main” stopped: Projector was disconnected"), "{}", d.toast());
    d.until("it waits", |d| d.state(1) == OutputState::WaitingForDisplay);
    d.act(Action::PresentPassage(john(17)));
    assert_eq!(d.state(2), OutputState::Live, "the stream is not affected");

    // It comes back with a new system id and another resolution.
    plug(&mut d, vec![laptop(), display("t:7", "Projector", (1920, 1080), 1600)]);
    // The message goes by itself, on a slow computer before the first picture is there.
    let mut told = false;
    d.until("it shows again, and says so", |d| {
        told |= d.toast().contains("“Main” is back on Projector");
        told && d.state(1) == OutputState::Live
    });
    assert_eq!(shown(&d), ["Projector"]);
    d.until("at the new size", |d| d.rt.state.outputs.screens[&OutputId(1)].size() == (1920, 1080));
}

#[test]
fn a_window_that_lands_on_the_wrong_display_is_taken_down_and_reported() {
    let mut d = desk_with(with(vec![OutputSpec { enabled: false, ..screen(1, "Main") }]), true);
    d.room.0.borrow_mut().misplace = Some(laptop());
    d.update(|s| desk::set_enabled(s, OutputId(1), true));
    d.until("it gives up", |d| matches!(d.state(1), OutputState::Error(_)));
    assert_eq!(shown(&d), [""; 0]);
    assert!(d.rt.state.outputs.status_line(OutputId(1)).contains("could not be placed on Projector"));
    assert!(!d.rt.state.core.outputs_available);
    d.room.0.borrow_mut().misplace = None;
    d.update(|s| desk::retry(s, Some(OutputId(1))));
    d.until("Try again works", |d| d.state(1) == OutputState::Live);
}

#[test]
fn a_window_that_cannot_open_says_so() {
    let mut d = desk_with(with(vec![OutputSpec { enabled: false, ..screen(1, "Main") }]), true);
    d.room.0.borrow_mut().fail = Some("no graphics".into());
    d.update(|s| desk::set_enabled(s, OutputId(1), true));
    d.until("it is reported", |d| d.rt.state.outputs.status_line(OutputId(1)).contains("could not open: no graphics"));
}

#[test]
fn turning_a_screen_off_hides_the_window_at_once_and_leaves_no_old_picture() {
    let mut d = desk_with(with(vec![screen(1, "Main")]), true);
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.update(|s| desk::set_enabled(s, OutputId(1), false));
    assert_eq!(shown(&d), ["Projector"], "the question comes first");
    d.update(|s| desk::answer(s, true));
    assert_eq!(shown(&d), [""; 0]);
    d.until("the picture is black", |d| d.rt.state.outputs.screens[&OutputId(1)].size() == (1, 1));
    d.until("nobody can see an output", |d| !d.rt.state.core.outputs_available);
}

#[test]
fn two_displays_alike_are_never_guessed_between() {
    let mut d = desk_with(with(vec![screen(1, "Main")]), true);
    d.until("it shows", |d| d.state(1) == OutputState::Live);
    plug(&mut d, vec![laptop(), display("t:8", "Projector", (1280, 720), 1600), display("t:9", "Projector", (1280, 720), 2880)]);
    d.until("it waits for a choice", |d| d.state(1) == OutputState::WaitingForDisplay);
    assert_eq!(shown(&d), [""; 0]);
    d.update(|s| {
        desk::select(s, OutputId(1));
        desk::choose_display(s, 2);
        desk::save(s);
        desk::answer(s, true);
    });
    d.until("it shows on the chosen one", |d| d.state(1) == OutputState::Live);
    assert_eq!(d.room.0.borrow().windows.last().unwrap().on.native.as_deref(), Some("t:9"));
}
