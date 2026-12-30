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

use rhema_core::{Core, TranslationCode};
use rhema_detect::PassageSearch;
use rhema_ui::{AppState, BibleView, Services, keymap, theme};
use rune::{App, AppHandle, AppSpec, Titlebar};
use services::listen::{Deps, Listen};

/// The Bible the desk opens on.
struct Opened {
    bible: Arc<dyn BibleView + Send + Sync>,
    primary: TranslationCode,
    /// Finds quoted verses; the sample has no search index.
    search: Option<Box<dyn PassageSearch>>,
    problem: Option<String>,
}

impl Opened {
    fn sample(problem: Option<String>) -> Self {
        Self { bible: Arc::new(demo::DemoBible::kjv()), primary: demo::kjv_code(), search: None, problem }
    }
}

/// The real Bible if it can be found and opened, else the built-in sample and the reason.
fn load_bible() -> Opened {
    let Some(path) = bible::locate() else {
        return Opened::sample(Some("Bible not found: using a small KJV sample. Run bible-build.".into()));
    };
    let real = match bible::RealBible::open(&path) {
        Ok(real) => real,
        Err(e) => {
            eprintln!("rhema: cannot open {}: {e}", path.display());
            let why = format!("{}: using a small KJV sample.", rhema_bible::DAMAGED_MESSAGE);
            return Opened::sample(Some(why));
        }
    };
    let Some(primary) = real.default_primary() else {
        return Opened::sample(Some("The Bible has no translations: using a small KJV sample.".into()));
    };
    let search = match real.search() {
        Ok(s) => Some(Box::new(s) as Box<dyn PassageSearch>),
        Err(e) => {
            eprintln!("rhema: paraphrase search is off: {e}");
            None
        }
    };
    Opened { bible: Arc::new(real), primary, search, problem: None }
}

fn state(with_demo: bool, listen: Option<Listen>) -> AppState {
    let sample = std::env::var_os("RHEMA_SAMPLE_BIBLE").is_some();
    let Opened { bible, primary, search, problem } = if sample { Opened::sample(None) } else { load_bible() };
    if let Some(l) = &listen {
        l.open(bible.clone(), search);
    }
    let services = Services {
        bible,
        effects: Box::new(effects::Runner {
            output: effects::StubSink::default(),
            listen,
        }),
    };
    let mut s = AppState::new(Core::new(primary), services);
    if let Some(msg) = problem {
        s.toast(msg);
    }
    if with_demo {
        demo::seed(&mut s);
    }
    s
}

fn init() -> AppState {
    state(false, None)
}

/// The desk. `listen` starts the listening service; without it Start does nothing (tests).
pub fn app(with_demo: bool, listen: impl FnOnce(AppHandle<AppState>) -> Option<Listen>) -> App<AppState> {
    let spec = AppSpec {
        min_size: Some((1280.0, 800.0)),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        poll: Some(rhema_ui::poll),
        scenes: &[("demo", demo::seed), ("trouble", demo::trouble), ("blocked", demo::blocked)],
        ..AppSpec::new("Rhema", (1512.0, 945.0), init, rhema_ui::desk)
    };
    let app = App::new(spec);
    let listen = listen(app.handle());
    let ready = listen.clone();
    app.init(move || state(with_demo, listen))
        .on_ready(move |_| {
            if let Some(l) = &ready {
                l.check();
            }
        })
        .on_key_capture(keymap::on_key)
        .titlebar(Titlebar::new(56.0))
}

fn main() {
    rune::prewarm_gpu();
    let with_demo = std::env::args().any(|a| a == "--demo");
    app(with_demo, |desk| Some(Listen::new(desk, Deps::real()))).run();
}

#[cfg(test)]
mod tests;
