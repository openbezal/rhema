//! Rhema: live scripture, songs and streaming for churches.
//!
//! `rhema` opens the desk on the real Bible (`data/bible.sqlite3`, built by `bible-build`, or
//! `$RHEMA_BIBLE_DB`); without it the desk falls back to a small built-in KJV sample.
//! `rhema --demo` fills the desk with demo detections.
//! Headless: `rhema --scene demo --snap desk.png --size 1512x945`.

#![forbid(unsafe_code)]

mod bible;
mod demo;
mod demo_data;
mod effects;
mod services;

use std::cell::OnceCell;
use std::rc::Rc;
use std::sync::Arc;

use rhema_core::Core;
use rhema_ui::{AppState, BibleView, Services, keymap, theme};
use rune::credentials::Credentials;
use rune::dirs::AppDirs;
use rune::{App, AppHandle, AppSpec, Titlebar, Tx};
use services::remote::Remote;
use services::{Emit, persist};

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

/// How to get back to the UI thread; filled in once the app exists.
type Desk = Rc<OnceCell<AppHandle<AppState>>>;

/// How to start. The default touches nothing outside the process.
#[derive(Default)]
pub struct Setup {
    pub with_demo: bool,
    /// Where to save; without it nothing is saved and there is no remote control.
    pub data: Option<persist::Config>,
    /// Instead of the installed Bible (tests).
    pub bible: Option<Arc<dyn BibleView + Send + Sync>>,
}

fn state(setup: Setup, desk: &Desk) -> AppState {
    let Setup { with_demo, data, bible } = setup;
    let sample = bible.is_none() && std::env::var_os("RHEMA_SAMPLE_BIBLE").is_some();
    let (bible, primary, problem) = if let Some(b) = bible {
        (b, demo::kjv_code(), None)
    } else if sample {
        (Arc::new(demo::DemoBible::kjv()) as Arc<dyn BibleView + Send + Sync>, demo::kjv_code(), None)
    } else {
        load_bible()
    };
    let mut runner = effects::Runner { output: effects::StubSink::default(), persist: None, remote: None };
    let mut problem = problem;
    if let (Some(mut cfg), Some(handle)) = (data, desk.get()) {
        cfg.real_bible &= !sample && problem.is_none();
        if let Err(e) = start_services(&mut runner, cfg, bible.clone(), handle) {
            tracing::error!(target: "rhema", "services did not start: {e}");
            problem = Some("Rhema could not start saving. Restart it before the service.".into());
        }
    }
    let services = Services { bible, effects: Box::new(runner) };
    let mut s = AppState::new(Core::new(primary), services);
    if let Some(msg) = problem {
        s.toast(msg);
    }
    if with_demo {
        demo::seed(&mut s);
    }
    s
}

fn start_services(
    runner: &mut effects::Runner<effects::StubSink>,
    cfg: persist::Config,
    bible: Arc<dyn BibleView + Send + Sync>,
    desk: &AppHandle<AppState>,
) -> std::io::Result<()> {
    let (to_desk, jobs) = (desk.clone(), desk.clone());
    let emit: Emit = Arc::new(move |ev| to_desk.update(move |s, tx| rhema_ui::data::receive(s, ev, tx)));
    let on_ui = Box::new(move |job: Box<dyn FnOnce(&mut AppState) + Send>| jobs.update(move |s, _| job(s)));
    runner.remote = Some(Remote::start(on_ui, emit.clone(), cfg.keys.clone())?);
    runner.persist = Some(persist::Persist::start(cfg, bible, emit)?);
    Ok(())
}

fn init() -> AppState {
    state(Setup::default(), &Desk::default())
}

pub fn app(setup: Setup) -> App<AppState> {
    let spec = AppSpec {
        min_size: Some((1280.0, 800.0)),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        poll: Some(rhema_ui::poll),
        scenes: demo_data::SCENES,
        ..AppSpec::new("Rhema", (1512.0, 945.0), init, rhema_ui::desk)
    };
    let desk = Desk::default();
    let for_state = desk.clone();
    let app = App::new_with(spec, move || state(setup, &for_state))
        .on_key_capture(keymap::on_key)
        .on_quit(|s: &mut AppState, _: &mut Tx| s.services.effects.closing())
        .titlebar(Titlebar::new(56.0));
    // The cell was made above, so this is its only value.
    let _ = desk.set(app.handle());
    app
}

/// This build's folders. They stay apart from the installed Rhema's (`com.openbezal.rhema`), whose
/// files are only read for the import.
const APP_ID: &str = "com.openbezal.rhema.live";

fn microphones() -> Vec<String> {
    use rhema_audio::backend::{Backend, CpalBackend};
    CpalBackend.devices().map_or_else(|_| Vec::new(), |l| l.iter().map(|d| d.name().to_owned()).collect())
}

/// Where a real run keeps its data. Demos and headless captures keep none, unless `RUNE_DIRS_ROOT`
/// moves every folder somewhere else.
fn data_config(with_demo: bool) -> Option<persist::Config> {
    let dirs = AppDirs::new(APP_ID)?;
    if with_demo || (rune::is_headless() && !dirs.is_rooted()) {
        return None;
    }
    Some(persist::Config {
        dir: dirs.data().to_owned(),
        logs: dirs.logs().to_owned(),
        old_app: dirs.sibling(rhema_store::legacy::OLD_IDENTIFIER).data().to_owned(),
        keys: Credentials::system(),
        microphones,
        real_bible: true,
    })
}

fn main() {
    let with_demo = std::env::args().any(|a| a == "--demo");
    let data = data_config(with_demo);
    // First, with its panic hook, so whatever goes wrong next is on record.
    let _log = data.as_ref().and_then(|d| {
        rhema_diag::init(&rhema_diag::LogConfig::new(&d.logs))
            .inspect_err(|e| eprintln!("rhema: no log file: {e}"))
            .ok()
    });
    rune::prewarm_gpu();
    app(Setup { with_demo, data, bible: None }).run();
}

#[cfg(test)]
mod tests;
