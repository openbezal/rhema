//! Rhema: live scripture, songs and streaming for churches.
//!
//! `rhema` opens the desk on the real Bible (`data/bible.sqlite3`, built by `bible-build`, or
//! `$RHEMA_BIBLE_DB`); without it the desk falls back to a small built-in KJV sample.
//! `rhema --demo` fills the desk with demo detections.
//! Headless: `rhema --scene demo --snap desk.png --size 1512x945`.

#![forbid(unsafe_code)]

mod bible;
mod demo;
mod services;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rhema_core::Core;
use rhema_ui::{AppState, BibleView, EffectSink, Services, keymap, theme};
use services::outputs::{self, OutputsHandle, rune_screens::RuneScreens};
use rune::{App, AppSpec, Titlebar};

/// The real Bible if it can be found and opened, else the built-in sample and the reason.
fn load_bible() -> (Arc<dyn BibleView + Send + Sync>, rhema_core::TranslationCode, Option<String>) {
    let sample = || -> (Arc<dyn BibleView + Send + Sync>, _) { (Arc::new(demo::DemoBible::kjv()), demo::kjv_code()) };
    let Some(path) = bible::locate() else {
        let (b, c) = sample();
        return (b, c, Some("Bible not found: using a small KJV sample. Run bible-build.".into()));
    };
    match bible::RealBible::open(&path) {
        Ok(real) => match real.default_primary() {
            Some(code) => (Arc::new(real), code, None),
            None => {
                let (b, c) = sample();
                (b, c, Some("The Bible has no translations: using a small KJV sample.".into()))
            }
        },
        Err(e) => {
            eprintln!("rhema: cannot open {}: {e}", path.display());
            let (b, c) = sample();
            (b, c, Some(format!("{}: using a small KJV sample.", rhema_bible::DAMAGED_MESSAGE)))
        }
    }
}

/// For an app that draws nothing outside the desk (tests).
struct NoOutputs;
impl EffectSink for NoOutputs {
    fn run(&mut self, _: Vec<rhema_core::Effect>) {}
}

fn state(with_demo: bool, outputs: Option<OutputsHandle>) -> AppState {
    let (bible, primary, problem) = if std::env::var_os("RHEMA_SAMPLE_BIBLE").is_some() {
        (Arc::new(demo::DemoBible::kjv()) as Arc<dyn BibleView + Send + Sync>, demo::kjv_code(), None)
    } else {
        load_bible()
    };
    let services = Services {
        bible,
        effects: match &outputs {
            Some(o) => Box::new(o.sink()),
            None => Box::new(NoOutputs),
        },
    };
    let mut s = AppState::new(Core::new(primary), services);
    if let Some(msg) = problem {
        s.toast(msg);
    }
    if let Some(o) = outputs {
        let settings = o.load();
        s.outputs.control = Some(Box::new(o));
        rhema_ui::outputs::load(&mut s, settings);
    }
    if with_demo {
        demo::seed(&mut s);
    }
    s
}

fn init() -> AppState {
    state(false, None)
}

#[cfg(test)]
pub fn app(with_demo: bool) -> App<AppState> {
    app_with(with_demo, || None)
}

fn app_with(with_demo: bool, outputs: impl FnOnce() -> Option<OutputsHandle> + 'static) -> App<AppState> {
    let spec = AppSpec {
        min_size: Some((1280.0, 800.0)),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        poll: Some(rhema_ui::poll),
        scenes: &[("demo", demo::seed)],
        ..AppSpec::new("Rhema", (1512.0, 945.0), init, rhema_ui::desk)
    };
    App::new_with(spec, move || state(with_demo, outputs()))
        .on_key_capture(keymap::on_key)
        .titlebar(Titlebar::new(56.0))
}

/// The app with its outputs. The demo's displays and NDI feeds are not real, so it never covers
/// a screen or sends anything to the network.
fn with_outputs(with_demo: bool, demo_outputs: bool) -> App<AppState> {
    let slot: outputs::rune_screens::AppSlot = Arc::new(OnceLock::new());
    let desk: outputs::rune_screens::DeskSlot = Rc::new(RefCell::new(None));
    let on_displays: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::default();
    let (app_slot, desk_slot, displays_slot) = (slot.clone(), desk.clone(), on_displays.clone());
    let start = move || {
        let wake: outputs::Wake = Arc::new({
            let app = app_slot.clone();
            move || {
                if let Some(a) = app.get() {
                    a.wake();
                }
            }
        });
        let (fake_ndi, store, host): (_, _, Box<dyn outputs::ScreenHost>) = if demo_outputs {
            (Some(outputs::fake::quiet_ndi()), outputs::MemoryStore(outputs::fake::demo_settings()), Box::new(outputs::fake::demo_screens()))
        } else {
            (None, outputs::MemoryStore::default(), Box::new(RuneScreens::new(app_slot, desk_slot)))
        };
        let options = outputs::Options { ndi: rhema_output::LoadOptions::default().with_exe_dirs(), fake_ndi, store: Box::new(store), wake };
        match OutputsHandle::start(options, host) {
            Ok(o) => {
                *displays_slot.borrow_mut() = Some(Box::new(o.display_listener()));
                Some(o)
            }
            Err(why) => {
                eprintln!("rhema: {why}");
                None
            }
        }
    };
    let app = app_with(with_demo, start)
        .on_window(move |w| *desk.borrow_mut() = Some(w.clone()))
        .on_displays(move |_, _| {
            if let Some(f) = &*on_displays.borrow() {
                f();
            }
        })
        // A snapshot waits for the real pictures.
        .settle_ready(Duration::from_secs(20), |s| s.outputs.control.as_ref().is_none_or(|c| c.is_settled()));
    let _ = slot.set(app.handle());
    app
}

fn main() {
    rhema_program::avoid_shader_cache_crash();
    rune::prewarm_gpu();
    let args: Vec<String> = std::env::args().collect();
    // `--scene demo` seeds the desk itself.
    let scene = args.iter().any(|a| a == "--scene");
    let with_demo = args.iter().any(|a| a == "--demo");
    with_outputs(with_demo, with_demo || scene).run();
}

#[cfg(test)]
mod tests;
