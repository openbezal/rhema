//! Rhema: live scripture, songs and streaming for churches.
//!
//! `rhema` opens the desk on an empty session; `rhema --demo` fills it with demo detections.
//! Headless: `rhema --scene demo --snap desk.png --size 1512x945`.

#![forbid(unsafe_code)]

mod demo;
mod effects;
mod kjv;

use std::sync::Arc;

use rhema_core::Core;
use rhema_ui::{AppState, Services, keymap, theme};
use rune::{App, AppSpec, Titlebar};

fn state(with_demo: bool) -> AppState {
    let bible = Arc::new(demo::DemoBible::kjv());
    let services = Services {
        bible,
        effects: Box::new(effects::Runner {
            output: effects::StubSink::default(),
        }),
    };
    let mut s = AppState::new(Core::new(demo::kjv_code()), services);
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
        scenes: &[("demo", demo::seed)],
        ..AppSpec::new("Rhema", (1512.0, 945.0), init, rhema_ui::desk)
    };
    App::new_with(spec, move || state(with_demo))
        .on_key_capture(keymap::on_key)
        .titlebar(Titlebar::new(56.0))
}

fn main() {
    rune::prewarm_gpu();
    let with_demo = std::env::args().any(|a| a == "--demo");
    app(with_demo).run();
}

#[cfg(test)]
mod tests;
