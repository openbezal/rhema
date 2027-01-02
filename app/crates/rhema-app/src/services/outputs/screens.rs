//! Full-screen windows on projectors and TVs (04-outputs §3). Runs on the UI thread.
//!
//! A window is only ever shown on the display the operator chose. If that display goes away, the
//! window is taken off screen at once and opened again when the display returns.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use parking_lot::Mutex;
use rhema_core::{DisplayKey, OutputId, OutputKind, OutputSettings};
use rhema_ui::outputs::DisplayChoice;
use rune::Pixels;

/// A window's life as its host reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowState {
    Opening,
    /// Its first (black) picture is drawn; it can be shown.
    Ready,
    Closed,
    Failed(String),
}

/// One full-screen window. Every call is made on the UI thread.
pub trait ScreenWindow {
    fn state(&self) -> WindowState;
    /// The display it is on, while it is shown and the system can tell.
    fn on(&self) -> Option<DisplayKey>;
    fn show(&self);
    /// Take it off the screen before returning.
    fn hide_now(&self);
    fn close(&self);
}

/// The system's displays and windows.
pub trait ScreenHost {
    fn displays(&self) -> Vec<DisplayKey>;
    /// The display the Rhema window is on.
    fn desk(&self) -> Option<DisplayKey>;
    /// Open a hidden, black, borderless window that exactly covers `on`.
    fn open(&mut self, id: OutputId, title: &str, on: &DisplayKey) -> Box<dyn ScreenWindow>;
}

/// What a display output's window is doing, for its status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenState {
    Waiting,
    Opening,
    Shown,
    Failed(String),
}

/// Shared with the status thread.
pub type ScreenStates = Arc<Mutex<BTreeMap<OutputId, ScreenState>>>;

/// How often a window that lands on the wrong display is opened again before giving up.
const TRIES: u8 = 3;

struct Open {
    window: Box<dyn ScreenWindow>,
    on: DisplayKey,
    shown: bool,
}

/// Everything about one display output that outlives its window.
struct Screen {
    pixels: Pixels,
    on_display: Arc<AtomicBool>,
    open: Option<Open>,
    tries: u8,
    /// Its display went away while it was in use: say so when it comes back.
    lost: bool,
}

impl Screen {
    /// Off the screen first, then closed: nobody sees the desktop or an old picture.
    fn take_down(&mut self) {
        self.on_display.store(false, Relaxed);
        if let Some(o) = self.open.take() {
            o.window.hide_now();
            o.window.close();
        }
    }
}

pub struct Screens {
    host: Box<dyn ScreenHost>,
    screens: BTreeMap<OutputId, Screen>,
    states: ScreenStates,
    displays: Vec<DisplayKey>,
    pub notices: Vec<String>,
}

fn label(d: &DisplayKey) -> String {
    d.name.clone().unwrap_or_else(|| "Display".into())
}

fn same_place(a: &DisplayKey, b: &DisplayKey) -> bool {
    a.native == b.native && a.size == b.size && a.position == b.position
}

impl Screens {
    pub fn new(host: Box<dyn ScreenHost>, states: ScreenStates) -> Self {
        let displays = host.displays();
        Screens { host, screens: BTreeMap::new(), states, displays, notices: Vec::new() }
    }

    /// The picture and the "someone can see it" flag that output `id` draws into.
    pub fn target(&mut self, id: OutputId) -> (Pixels, Arc<AtomicBool>) {
        let s = self.screens.entry(id).or_insert_with(|| Screen { pixels: Pixels::default(), on_display: Arc::default(), open: None, tries: 0, lost: false });
        (s.pixels.clone(), s.on_display.clone())
    }

    pub fn pictures(&self) -> BTreeMap<OutputId, Pixels> {
        self.screens.iter().map(|(id, s)| (*id, s.pixels.clone())).collect()
    }

    /// The connected display `want` means, if it is there.
    pub fn find(&self, want: Option<&DisplayKey>) -> Option<&DisplayKey> {
        self.displays.get(want?.find(&self.displays)?)
    }

    /// Look at the connected displays again. `true` if they changed.
    pub fn refresh(&mut self) -> bool {
        let now = self.host.displays();
        let changed = now != self.displays;
        self.displays = now;
        changed
    }

    pub fn choices(&self) -> Vec<DisplayChoice> {
        let desk = self.host.desk();
        self.displays
            .iter()
            .map(|d| {
                let twins = self.displays.iter().filter(|o| o.name == d.name).count() > 1;
                let at = if twins { format!(" at {}, {}", d.position.0, d.position.1) } else { String::new() };
                DisplayChoice { key: d.clone(), label: label(d) + &at, has_desk: desk.as_ref().is_some_and(|k| k.native == d.native && k.name == d.name) }
            })
            .collect()
    }

    /// Give up on nothing: the operator asked to try again.
    pub fn retry(&mut self, id: OutputId) {
        if let Some(s) = self.screens.get_mut(&id) {
            s.take_down();
            s.tries = 0;
        }
        self.states.lock().remove(&id);
    }

    /// Bring every window in line with the settings and the displays that are connected.
    pub fn step(&mut self, settings: &OutputSettings) {
        let wanted: Vec<_> = settings.outputs.iter().filter(|o| o.enabled && o.kind == OutputKind::Display).collect();
        for (id, s) in &mut self.screens {
            if !wanted.iter().any(|o| o.id == *id) {
                s.take_down();
                (s.tries, s.lost) = (0, false);
            }
        }
        self.states.lock().retain(|id, _| wanted.iter().any(|o| o.id == *id));
        for o in wanted {
            self.target(o.id);
            let on = self.find(o.display.as_ref()).cloned();
            let Some(s) = self.screens.get_mut(&o.id) else { continue };
            let state = match on {
                Some(d) => step_one(&mut *self.host, &mut self.notices, s, o.id, &o.name, &d),
                None => {
                    if s.open.is_some() {
                        let name = o.display.as_ref().map_or_else(|| "its display".into(), label);
                        self.notices.push(format!("“{}” stopped: {name} was disconnected. It comes back when the display does.", o.name));
                        s.lost = true;
                    }
                    s.take_down();
                    s.tries = 0;
                    ScreenState::Waiting
                }
            };
            self.states.lock().insert(o.id, state);
        }
    }

    /// Whether a window is on its way, so the next step should come soon.
    pub fn is_busy(&self) -> bool {
        self.states.lock().values().any(|s| *s == ScreenState::Opening)
    }

    pub fn close_all(&mut self) {
        for s in self.screens.values_mut() {
            s.take_down();
        }
        self.states.lock().clear();
    }
}

fn step_one(host: &mut dyn ScreenHost, notices: &mut Vec<String>, s: &mut Screen, id: OutputId, name: &str, d: &DisplayKey) -> ScreenState {
    // The display moved, changed size, or another one was chosen: a new window on it.
    if s.open.as_ref().is_some_and(|o| !same_place(&o.on, d)) {
        s.take_down();
        s.tries = 0;
    }
    if s.tries >= TRIES {
        return ScreenState::Failed(format!("The full-screen window could not be placed on {}.", label(d)));
    }
    let open = s.open.get_or_insert_with(|| Open { window: host.open(id, name, d), on: d.clone(), shown: false });
    match open.window.state() {
        WindowState::Opening => ScreenState::Opening,
        WindowState::Failed(why) => {
            s.on_display.store(false, Relaxed);
            ScreenState::Failed(format!("The full-screen window could not open: {why}"))
        }
        WindowState::Closed => {
            s.take_down();
            s.tries += 1;
            ScreenState::Opening
        }
        WindowState::Ready => {
            if !open.shown {
                open.window.show();
                open.shown = true;
            }
            match open.window.on() {
                Some(at) if at.native != d.native => {
                    // The system put it somewhere else, perhaps on the operator's screen.
                    s.take_down();
                    s.tries += 1;
                    ScreenState::Opening
                }
                Some(_) => {
                    if !s.on_display.swap(true, Relaxed) && std::mem::take(&mut s.lost) {
                        notices.push(format!("“{name}” is back on {}.", label(d)));
                    }
                    s.tries = 0;
                    ScreenState::Shown
                }
                None => ScreenState::Opening,
            }
        }
    }
}
