//! Real displays and windows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use rhema_core::{DisplayKey, OutputId};
use rhema_ui::{AppState, keymap};
use rune::{AppHandle, CloseResponse, Display, Key, NativeDisplayId, SharedWindowSpec, WindowHandle, WindowOptions};

use super::screens::{ScreenHost, ScreenWindow, WindowState};

/// The running app, once there is one.
pub type AppSlot = Arc<OnceLock<AppHandle<AppState>>>;
/// The desk's own window, once it is open.
pub type DeskSlot = Rc<RefCell<Option<WindowHandle>>>;

/// Above the menu bar and the Dock (`NSStatusWindowLevel`).
const LEVEL: isize = 25;
/// On every Space, beside full-screen apps, and out of Mission Control and ⌘`.
const BEHAVIOUR: usize = 1 | (1 << 4) | (1 << 6) | (1 << 8);

pub struct RuneScreens {
    app: AppSlot,
    desk: DeskSlot,
    opened: Cell<u32>,
}

impl RuneScreens {
    pub fn new(app: AppSlot, desk: DeskSlot) -> Self {
        RuneScreens { app, desk, opened: Cell::new(0) }
    }
}

pub fn key_of(d: &Display) -> DisplayKey {
    let native = d.native_id().map(|n| match n {
        NativeDisplayId::MacOS(id) => format!("macos:{id}"),
        NativeDisplayId::Windows(id) => format!("windows:{id}"),
        NativeDisplayId::X11Crtc(id) => format!("x11-crtc:{id}"),
        NativeDisplayId::X11Output(id) => format!("x11-output:{id}"),
        NativeDisplayId::Wayland(id) => format!("wayland:{id}"),
    });
    DisplayKey { native, name: d.name.clone(), size: d.size, position: d.position }
}

struct RuneWindow(Option<WindowHandle>);

impl ScreenWindow for RuneWindow {
    fn state(&self) -> WindowState {
        match &self.0 {
            None => WindowState::Failed("Rhema is still starting.".into()),
            Some(w) => match w.failure() {
                Some(why) => WindowState::Failed(why),
                None if w.is_closed() => WindowState::Closed,
                // Not `is_ready`: that is its first picture, and a hidden window never draws one.
                None => WindowState::Ready,
            },
        }
    }
    fn on(&self) -> Option<DisplayKey> {
        // Until its first picture is there, nobody can see it.
        self.0.as_ref().filter(|w| w.is_ready())?.display().as_ref().map(key_of)
    }
    fn show(&self) {
        if let Some(w) = &self.0 {
            w.show();
        }
    }
    fn hide_now(&self) {
        if let Some(w) = &self.0 {
            w.hide_now();
        }
    }
    fn close(&self) {
        if let Some(w) = &self.0 {
            w.close();
        }
    }
}

impl ScreenHost for RuneScreens {
    fn displays(&self) -> Vec<DisplayKey> {
        rune::displays().iter().map(key_of).collect()
    }
    fn desk(&self) -> Option<DisplayKey> {
        self.desk.borrow().as_ref()?.display().as_ref().map(key_of)
    }
    fn open(&mut self, id: OutputId, title: &str, on: &DisplayKey) -> Box<dyn ScreenWindow> {
        // Looked up by exact id: a missing display must never fall back to the main one.
        let Some(display) = rune::displays().into_iter().find(|d| key_of(d) == *on) else { return Box::new(RuneWindow(None)) };
        let n = self.opened.get() + 1;
        self.opened.set(n);
        let mut options = WindowOptions::overlay(&display).macos(|m| m.level(LEVEL).collection_behavior(BEHAVIOUR).shadow(false));
        options.transparent = false;
        options.click_through = false;
        options.visible = false;
        let scale = display.scale.max(0.1);
        let size = ((f64::from(display.size.0) / scale) as f32, (f64::from(display.size.1) / scale) as f32);
        // The key ends in the output's id: `screen_window` reads it.
        let spec = SharedWindowSpec::new(format!("screen-{n}-{}", id.0), format!("Rhema: {title}"), size, rhema_ui::screen_window)
            .options(options)
            .open_inactive()
            // Only the desk turns it off (OUT-28); keys pressed on it still work the desk.
            .on_close_request(|_, _| CloseResponse::Defer)
            .on_key_capture(|s, ev, tx| (matches!(ev.key, Key::Escape) && !ev.mods.shift) || keymap::on_key(s, ev, tx));
        Box::new(RuneWindow(self.app.get().map(|a| a.open_shared_window(spec))))
    }
}
