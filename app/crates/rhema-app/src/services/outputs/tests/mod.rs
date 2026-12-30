//! The desk, its outputs and the real compositor together, with displays, windows and senders
//! that exist only in memory.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rhema_core::{Action, ClearMode, LiveContent, OperatorVia, OutputState, Passage, PassageRef};
use rhema_output::{Fault, Frame, VideoOut};
use rhema_program::theme;
use rhema_ui::{AppState, dispatch, outputs as desk};
use rune::{Env, Runtime};

use super::fake::{FakeScreens, display};
use super::*;

mod ndi_e2e;
mod screen_windows;

const LONG: Duration = Duration::from_secs(20);

/// What one fake NDI feed was sent: when, which Live revision, which page, and the picture.
#[derive(Clone)]
struct Shot {
    at: Instant,
    rev: u64,
    page: u16,
    size: (u32, u32),
    pixels: Arc<[u8]>,
}

impl Shot {
    /// Every pixel is the same.
    fn is_flat(&self) -> bool {
        self.pixels.chunks_exact(4).all(|p| p == &self.pixels[..4])
    }
}

#[derive(Default)]
struct Feed {
    shots: Vec<Shot>,
    started: u32,
    /// Refuse to start, with this error.
    refuse: Option<String>,
    /// How long closing the sender takes.
    slow_stop: Duration,
}

/// Every fake feed by name.
#[derive(Clone, Default)]
struct Network(Arc<Mutex<BTreeMap<String, Feed>>>);

impl Network {
    fn with<R>(&self, name: &str, f: impl FnOnce(&mut Feed) -> R) -> R {
        f(self.0.lock().unwrap().entry(name.into()).or_default())
    }
    fn last(&self, name: &str) -> Option<Shot> {
        self.with(name, |f| f.shots.last().cloned())
    }
    fn fake(&self) -> FakeNdi {
        let net = self.clone();
        Arc::new(move |name| {
            let (net, name) = (net.clone(), name.to_owned());
            Arc::new(move || {
                net.with(&name, |f| match &f.refuse {
                    Some(why) => Err(why.clone()),
                    None => {
                        f.started += 1;
                        Ok(())
                    }
                })?;
                Ok(Box::new(Sender(net.clone(), name.clone())) as Box<dyn VideoOut>)
            })
        })
    }
}

struct Sender(Network, String);
impl VideoOut for Sender {
    fn send(&mut self, f: &Frame) -> Result<(), String> {
        let shot = Shot { at: Instant::now(), rev: f.present_rev.0, page: f.page, size: (f.width, f.height), pixels: f.pixels.clone() };
        self.0.with(&self.1, |feed| feed.shots.push(shot));
        Ok(())
    }
}
impl Drop for Sender {
    fn drop(&mut self) {
        let wait = self.0.with(&self.1, |f| f.slow_stop);
        std::thread::sleep(wait);
    }
}

struct Desk {
    rt: Runtime<AppState>,
    net: Network,
    room: FakeScreens,
    svc: Arc<OutputService>,
}

fn laptop() -> rhema_core::DisplayKey {
    display("t:1", "Laptop", (1600, 1000), 0)
}
fn projector() -> rhema_core::DisplayKey {
    display("t:2", "Projector", (1280, 720), 1600)
}

/// The app with these outputs, as `main` starts it.
fn desk_with(settings: OutputSettings, fake: bool) -> Desk {
    let (net, room) = (Network::default(), FakeScreens::default());
    {
        let mut r = room.0.borrow_mut();
        r.displays = vec![laptop(), projector()];
        r.desk = Some(laptop());
    }
    let options = Options { ndi: ndi_e2e::runtime(), fake_ndi: fake.then(|| net.fake()), settings, wake: Arc::new(|| {}) };
    let handle = OutputsHandle::start(options, Box::new(room.clone())).unwrap();
    let svc = handle.service().clone();
    let mut rt = crate::app(crate::Setup { outputs: Some(Box::new(move || Some(handle))), ..Default::default() }, |_| None).headless_runtime((1512.0, 945.0), Env::new(true, 1.0));
    rt.frame(1.0 / 60.0);
    Desk { rt, net, room, svc }
}

fn ndi(id: u32, name: &str, theme: &str) -> OutputSpec {
    OutputSpec { id: OutputId(id), name: name.into(), enabled: true, kind: OutputKind::Ndi, theme: theme.into(), size: (1280, 720), ..OutputSpec::default() }
}
fn screen(id: u32, name: &str) -> OutputSpec {
    OutputSpec { kind: OutputKind::Display, display: Some(projector()), ..ndi(id, name, theme::CLASSIC_DARK) }
}
fn with(outputs: Vec<OutputSpec>) -> OutputSettings {
    OutputSettings { outputs, monitor: None }.sanitized()
}
/// A projector, lower thirds for the stream and a second feed.
fn three() -> OutputSettings {
    with(vec![OutputSpec { main: true, ..ndi(1, "Main", theme::CLASSIC_DARK) }, OutputSpec { see_through: true, ..ndi(2, "Stream", theme::LOWER_THIRDS) }, ndi(3, "Overflow", theme::MODERN_LIGHT)])
}

impl Desk {
    /// Draw frames of the desk until `done`, or fail.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Desk) -> bool) {
        let end = Instant::now() + LONG;
        while !done(self) {
            if Instant::now() >= end {
                let o = &self.rt.state.outputs;
                let feeds: Vec<_> = self.net.0.lock().unwrap().iter().map(|(n, f)| (n.clone(), f.shots.len(), f.shots.last().map(|s| s.rev))).collect();
                panic!("never happened: {what}\nreports {:?}\nproblem {:?}\nfeeds {feeds:?}\n{:?}\n{:?}\n{:#?}", o.reports, o.problem, self.svc.health(), self.svc.compositor(), self.svc.status());
            }
            std::thread::sleep(Duration::from_millis(5));
            self.rt.frame(0.005);
        }
    }
    fn run_for(&mut self, d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
            self.rt.frame(0.005);
        }
    }
    fn update(&mut self, f: impl FnOnce(&mut AppState)) {
        self.rt.update(|s, _| f(s));
        self.rt.frame(0.005);
    }
    fn act(&mut self, a: Action) {
        self.update(|s| {
            dispatch(s, a, OperatorVia::Ui);
        });
    }
    fn on_air(&mut self) {
        self.until("someone can see an output", |d| d.rt.state.core.outputs_available);
        self.act(Action::LiveSet(true));
        assert!(self.rt.state.core.on_air);
    }
    fn rev(&self) -> u64 {
        self.rt.state.core.live.rev.0
    }
    fn state(&self, id: u32) -> OutputState {
        self.rt.state.outputs.report(OutputId(id)).state
    }
    /// Every feed's newest picture is of what is Live now.
    fn all_show_live(&mut self, names: &[&str]) {
        let rev = self.rev();
        let got: Vec<_> = names.iter().map(|n| self.net.last(n).map(|s| s.rev)).collect();
        self.until(&format!("{names:?} show revision {rev} (had {got:?})"), |d| names.iter().all(|n| d.net.last(n).is_some_and(|s| s.rev == rev)));
    }
    fn toast(&self) -> String {
        self.rt.state.ui.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default()
    }
}

fn john(v: u16) -> Passage {
    Passage::verse(PassageRef::new(43, 3, v).unwrap())
}
const NAMES: [&str; 3] = ["Main", "Stream", "Overflow"];

#[test]
fn three_outputs_run_at_once_and_one_is_edited_while_the_others_keep_sending() {
    let mut d = desk_with(three(), true);
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&NAMES);
    let first: Vec<Shot> = NAMES.iter().map(|n| d.net.last(n).unwrap()).collect();
    assert!(first.iter().all(|s| !s.is_flat()), "words on all three");
    assert!(first[0].pixels != first[1].pixels && first[1].pixels != first[2].pixels && first[0].pixels != first[2].pixels, "each in its own theme");

    // A new theme for the stream, then a new size, which restarts it.
    let (from, at) = (Instant::now(), OutputId(2));
    d.update(|s| {
        desk::select(s, at);
        desk::edit(s, |e| e.theme = theme::CLASSIC_DARK.into());
        desk::save(s);
        assert!(s.outputs.ask.is_none());
    });
    d.until("the new theme is sent", |d| d.net.last("Stream").is_some_and(|s| s.pixels != first[1].pixels));
    assert_eq!(d.net.with("Stream", |f| f.started), 1, "a theme never restarts the feed");
    d.update(|s| {
        desk::edit(s, |e| e.size = (1920, 1080));
        desk::save(s);
        assert_eq!(s.outputs.ask.as_ref().unwrap().go, "Restart output");
        desk::answer(s, true);
    });
    d.until("the new size is sent", |d| d.net.last("Stream").is_some_and(|s| s.size == (1920, 1080)));
    assert_eq!(d.net.with("Stream", |f| f.started), 2);
    d.run_for(Duration::from_millis(300));
    for n in ["Main", "Overflow"] {
        d.net.with(n, |f| {
            assert_eq!(f.started, 1, "{n} was not touched");
            let times: Vec<Instant> = f.shots.iter().map(|s| s.at).filter(|t| *t > from).collect();
            let gap = times.windows(2).map(|w| w[1] - w[0]).max().unwrap();
            assert!(gap < Duration::from_millis(300), "{n} paused for {gap:?}");
        });
    }

    // Clear, then Black, reach all three, and nothing old follows.
    d.act(Action::Clear);
    let rev = d.rev();
    d.all_show_live(&NAMES);
    d.run_for(Duration::from_millis(300));
    for n in NAMES {
        d.net.with(n, |f| {
            let cleared = f.shots.iter().position(|s| s.rev == rev).unwrap();
            assert!(f.shots[cleared..].iter().all(|s| s.rev == rev), "{n}: nothing stale after Clear");
        });
    }
    assert!(d.net.last("Overflow").unwrap().is_flat());
    d.act(Action::PresentPassage(john(17)));
    d.all_show_live(&NAMES);
    d.act(Action::Black);
    d.until("Black everywhere", |d| NAMES.iter().all(|n| d.net.last(n).unwrap().is_flat()));
}

#[test]
fn a_copy_runs_beside_the_original_and_removing_it_leaves_the_rest() {
    let mut d = desk_with(three(), true);
    d.until("all three run", |d| (1..=3).all(|i| d.state(i) == OutputState::Live));
    d.update(|s| desk::duplicate(s, OutputId(3)));
    let copy = d.rt.state.outputs.selected.unwrap();
    assert_eq!(d.state(copy.0), OutputState::Off, "a copy starts turned off");
    let name = d.rt.state.outputs.settings.get(copy).unwrap().name.clone();
    d.update(|s| desk::set_enabled(s, copy, true));
    d.until("the copy runs", |d| d.state(copy.0) == OutputState::Live);
    d.until("and sends", |d| d.net.last(&name).is_some());
    d.update(|s| {
        desk::remove(s, copy);
        desk::answer(s, true);
    });
    d.until("it stops", |d| d.svc.status().iter().all(|s| s.id != copy));
    let n = d.net.with("Main", |f| f.shots.len());
    d.until("the others still send", |d| d.net.with("Main", |f| f.shots.len() > n + 5));
}

#[test]
fn a_slow_stop_holds_up_neither_the_desk_nor_clear_on_the_others() {
    let mut d = desk_with(three(), true);
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&NAMES);
    d.net.with("Stream", |f| f.slow_stop = Duration::from_secs(3));
    let t = Instant::now();
    d.update(|s| {
        desk::set_enabled(s, OutputId(2), false);
        desk::answer(s, true);
    });
    d.act(Action::Clear);
    assert!(t.elapsed() < Duration::from_secs(1), "the desk waited {:?}", t.elapsed());
    d.all_show_live(&["Main", "Overflow"]);
    assert!(t.elapsed() < Duration::from_millis(2500), "Clear waited for the slow one: {:?}", t.elapsed());
}

#[test]
fn a_missing_ndi_runtime_is_explained_and_try_again_works() {
    let mut d = desk_with(with(vec![ndi(1, "Main", theme::CLASSIC_DARK), ndi(2, "Stream", theme::CLASSIC_DARK)]), true);
    d.until("both run", |d| d.state(1) == OutputState::Live && d.state(2) == OutputState::Live);
    d.net.with("Late", |f| f.refuse = Some("NDI runtime not found. Tried:\n  /usr/local/lib/libndi.dylib".into()));
    d.update(|s| {
        desk::add(s, OutputKind::Ndi);
        s.outputs.name.text = "Late".into();
        desk::edit(s, |e| e.enabled = true);
        desk::save(s);
    });
    let id = d.rt.state.outputs.selected.unwrap();
    d.until("it fails", |d| matches!(d.state(id.0), OutputState::Error(_)));
    let line = d.rt.state.outputs.status_line(id);
    assert!(line.starts_with("NDI is not installed on this computer.") && !line.contains("libndi"), "{line}");
    assert!(d.rt.state.outputs.needs_attention());
    d.net.with("Late", |f| f.refuse = None);
    d.update(|s| desk::retry(s, Some(id)));
    d.until("it runs after Try again", |d| d.state(id.0) == OutputState::Live);
    assert!(!d.rt.state.outputs.needs_attention(), "the old error is gone");
    assert_eq!(d.net.with("Main", |f| f.started), 1);
}

#[test]
fn the_desks_own_pictures_are_real_and_never_an_audience() {
    let mut d = desk_with(with(vec![OutputSpec { enabled: false, ..screen(1, "Main") }]), true);
    d.update(|s| s.outputs.preview = s.outputs.preview.take());
    d.act(Action::PreviewSet(john(16)));
    d.until("both monitors have a picture", |d| {
        let o = &d.rt.state.outputs;
        o.pictures.get(&OutputId(1)).is_some_and(|p| p.size().0 > 1) && o.preview.as_ref().is_some_and(|p| p.size().0 > 1)
    });
    d.run_for(Duration::from_millis(700));
    assert!(!d.rt.state.core.outputs_available, "only the operator sees those");
    d.act(Action::LiveToggle);
    assert!(d.rt.state.ui.confirm.is_some(), "going live asks first");
}

#[test]
fn next_and_previous_turn_pages_before_verses() {
    let mut d = desk_with(three(), true);
    d.on_air();
    let long = Passage { book: 43, chapter: 3, start: 16, end: 24 };
    d.act(Action::PresentPassage(long));
    d.until("the pages are counted", |d| d.rt.state.core.live_page().1 > 1);
    let count = d.rt.state.core.live_page().1;
    let rev = d.rev();
    d.all_show_live(&NAMES);
    for page in 1..count {
        d.act(Action::VerseNext);
        assert_eq!((d.rt.state.core.live_page().0, d.rev()), (page, rev), "the page turns, Live stays");
        d.until("every feed turns the page", |d| NAMES.iter().all(|n| d.net.last(n).unwrap().page == page));
    }
    d.act(Action::VersePrev);
    d.until("and back", |d| NAMES.iter().all(|n| d.net.last(n).unwrap().page == count - 2));
    for _ in 0..2 {
        d.act(Action::VerseNext);
    }
    assert!(d.rev() > rev && d.rt.state.core.live_passage() != Some(long), "after the last page, the next verse");
}

#[test]
fn a_drawing_failure_is_reported_and_clear_still_reaches_everyone() {
    let mut d = desk_with(three(), true);
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&NAMES);
    for _ in 0..40 {
        d.svc.inject(Fault::Panic);
    }
    d.act(Action::PresentPassage(john(17)));
    d.until("the operator is told", |d| d.rt.state.outputs.problem.is_some());
    let t = Instant::now();
    d.act(Action::Clear);
    assert!(matches!(d.rt.state.core.live.content, LiveContent::Cleared(ClearMode::Transparent | ClearMode::Background | ClearMode::Black)));
    d.all_show_live(&NAMES);
    println!("Clear with drawing broken, through the desk: {:?}", t.elapsed());
    for _ in 0..6 {
        d.update(|s| desk::retry(s, None));
        d.run_for(Duration::from_millis(150));
    }
    d.act(Action::PresentPassage(john(18)));
    d.all_show_live(&NAMES);
    d.until("the warning goes away", |d| d.rt.state.outputs.problem.is_none());
}
