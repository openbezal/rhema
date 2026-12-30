//! Rhema: live scripture, songs and streaming for churches.
//!
//! `rhema` opens the desk on the real Bible (`data/bible.sqlite3`, built by `bible-build`, or
//! `$RHEMA_BIBLE_DB`); without it the desk falls back to a small built-in KJV sample.
//! `rhema --demo` fills the desk with demo detections.
//! Headless: `rhema --scene demo --snap desk.png --size 1512x945`.

#![forbid(unsafe_code)]

mod bible;
mod demo;
mod effects;
mod services;

use std::sync::Arc;

use rhema_core::Core;
use rhema_ui::{AppState, BibleView, Services, keymap, theme, themes};
use services::themes::{Library, MemoryStore, demo as demo_themes};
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

fn state(with_demo: bool) -> AppState {
    let (bible, primary, problem) = if std::env::var_os("RHEMA_SAMPLE_BIBLE").is_some() {
        (Arc::new(demo::DemoBible::kjv()) as Arc<dyn BibleView + Send + Sync>, demo::kjv_code(), None)
    } else {
        load_bible()
    };
    let services = Services {
        bible,
        effects: Box::new(effects::Runner {
            output: effects::StubSink::default(),
        }),
        themes: Box::new(Library::new(MemoryStore::default())),
    };
    let mut s = AppState::new(Core::new(primary), services);
    themes::publish(&mut s, None);
    if let Some(msg) = problem {
        s.toast(msg);
    }
    if with_demo {
        demo::seed(&mut s);
    }
    s
}

fn init() -> AppState {
    state(false)
}

pub fn app(with_demo: bool) -> App<AppState> {
    let spec = AppSpec {
        min_size: Some((1280.0, 800.0)),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        poll: Some(rhema_ui::poll),
        scenes: &[("demo", demo::seed), ("themes", demo_themes::gallery), ("theme-builder", demo_themes::builder)],
        ..AppSpec::new("Rhema", (1512.0, 945.0), init, rhema_ui::desk)
    };
    App::new_with(spec, move || state(with_demo))
        .on_key_capture(keymap::on_key)
        .on_close_request(themes::on_close_request)
        .on_quit_request(themes::on_quit_request)
        .titlebar(Titlebar::new(56.0))
}

fn main() {
    rune::prewarm_gpu();
    let with_demo = std::env::args().any(|a| a == "--demo");
    app(with_demo).run();
}

#[cfg(test)]
mod tests;
