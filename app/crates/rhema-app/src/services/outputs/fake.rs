//! Displays, windows and NDI senders that exist only in memory, for the demo and the tests:
//! nothing covers a real screen or reaches the network.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rhema_core::{DisplayKey, OutputId, OutputKind, OutputSettings, OutputSpec};
use rhema_output::{Frame, VideoOut};

use super::{FakeFeed, ScreenHost, ScreenWindow, WindowState};

#[derive(Default)]
pub struct FakeWindow {
    #[cfg_attr(not(test), expect(dead_code, reason = "tests look at it"))]
    pub id: Option<OutputId>,
    pub on: DisplayKey,
    pub shown: bool,
    pub closed: bool,
    pub failed: Option<String>,
}

#[derive(Default)]
pub struct Room {
    pub displays: Vec<DisplayKey>,
    pub desk: Option<DisplayKey>,
    /// Every window ever opened, oldest first.
    pub windows: Vec<FakeWindow>,
    /// The system puts new windows here instead of where they were asked to go.
    pub misplace: Option<DisplayKey>,
    pub fail: Option<String>,
}

#[derive(Clone, Default)]
pub struct FakeScreens(pub Rc<RefCell<Room>>);

struct Handle(FakeScreens, usize);

impl Handle {
    fn with<R>(&self, f: impl FnOnce(&mut FakeWindow) -> R) -> Option<R> {
        self.0.0.borrow_mut().windows.get_mut(self.1).map(f)
    }
}

impl ScreenWindow for Handle {
    fn state(&self) -> WindowState {
        self.with(|w| match &w.failed {
            Some(why) => WindowState::Failed(why.clone()),
            None if w.closed => WindowState::Closed,
            None => WindowState::Ready,
        })
        .unwrap_or(WindowState::Closed)
    }
    fn on(&self) -> Option<DisplayKey> {
        self.with(|w| w.shown.then(|| w.on.clone())).flatten()
    }
    fn show(&self) {
        self.with(|w| w.shown = true);
    }
    fn hide_now(&self) {
        self.with(|w| w.shown = false);
    }
    fn close(&self) {
        self.with(|w| w.closed = true);
    }
}

impl ScreenHost for FakeScreens {
    fn displays(&self) -> Vec<DisplayKey> {
        self.0.borrow().displays.clone()
    }
    fn desk(&self) -> Option<DisplayKey> {
        self.0.borrow().desk.clone()
    }
    fn open(&mut self, id: OutputId, _: &str, on: &DisplayKey) -> Box<dyn ScreenWindow> {
        let mut r = self.0.borrow_mut();
        let on = r.misplace.clone().unwrap_or_else(|| on.clone());
        let failed = r.fail.clone();
        r.windows.push(FakeWindow { id: Some(id), on, shown: false, closed: false, failed });
        Box::new(Handle(self.clone(), r.windows.len() - 1))
    }
}

pub fn display(native: &str, name: &str, size: (u32, u32), x: i32) -> DisplayKey {
    DisplayKey { native: Some(native.into()), name: Some(name.into()), size, position: (x, 0) }
}

struct Nowhere;
impl VideoOut for Nowhere {
    fn send(&mut self, _: &Frame) -> Result<(), String> {
        Ok(())
    }
    fn connections(&mut self) -> Option<u32> {
        Some(1)
    }
}

/// A feed that sends nothing.
pub fn quiet_feed() -> FakeFeed {
    Arc::new(|_| Arc::new(|| Ok(Box::new(Nowhere) as Box<dyn VideoOut>)))
}

/// The demo's room: a laptop and a projector.
pub fn demo_screens() -> FakeScreens {
    let laptop = display("demo:1", "Built-in display", (3024, 1964), 0);
    FakeScreens(Rc::new(RefCell::new(Room { desk: Some(laptop.clone()), displays: vec![laptop, display("demo:2", "Epson projector", (1920, 1080), 3024)], ..Room::default() })))
}

/// The demo's outputs: a projector, a lower-thirds feed for the stream and a second feed.
pub fn demo_settings() -> OutputSettings {
    let spec = |id, name: &str, theme: &str| OutputSpec { id: OutputId(id), name: name.into(), enabled: true, theme: theme.into(), ..OutputSpec::default() };
    let ndi = |s: OutputSpec| OutputSpec { kind: OutputKind::Ndi, ..s };
    OutputSettings {
        outputs: vec![
            OutputSpec { main: true, display: Some(display("demo:2", "Epson projector", (1920, 1080), 3024)), ..spec(1, "Main screen", rhema_program::theme::CLASSIC_DARK) },
            OutputSpec { see_through: true, ..ndi(spec(2, "Livestream", rhema_program::theme::LOWER_THIRDS)) },
            ndi(spec(3, "Overflow room", rhema_program::theme::MODERN_LIGHT)),
        ],
        ..OutputSettings::default()
    }
}
