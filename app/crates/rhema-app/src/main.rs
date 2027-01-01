//! Rhema: live scripture and songs for churches.
//!
//! `rhema` opens the desk on the real Bible (`data/bible.sqlite3`, built by `bible-build`, or
//! `$RHEMA_BIBLE_DB`); without it the desk falls back to a small built-in KJV sample.
//! `rhema --demo` fills the desk with demo detections.
//! Headless: `rhema --scene demo --snap desk.png --size 1512x945`.

#![forbid(unsafe_code)]
// Without this Windows opens a black console window behind the desk.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod bible;
mod demo;
mod demo_data;
mod demo_songs;
mod effects;
mod services;
mod window;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bible::LiveBible;
use rhema_core::{Core, OutputSettings, TranslationCode};
use rhema_detect::PassageSearch;
use rhema_ui::{AppState, BibleView, Services, keymap, theme, themes};
use rune::credentials::Credentials;
use rune::dirs::AppDirs;
use rune::{App, AppHandle, AppSpec, Titlebar, Tx};
use services::keys::{KeyStore, Keyring};
use services::listen::{Deps, Listen, key};
use services::outputs::{self, OutputsHandle, rune_screens::RuneScreens};
use services::remote::Remote;
use services::{setup, update};
use services::songs::Songs;
use services::themes::disk::{DiskStore, Shelf};
use services::themes::{Library, MemoryStore};
use services::{Emit, persist};

/// The Bible the desk opens on.
struct Opened {
    bible: Arc<dyn BibleView + Send + Sync>,
    /// The same, when it is the real one and can be replaced by a fuller one.
    live: Option<Arc<LiveBible>>,
    primary: TranslationCode,
    /// Finds quoted verses; the sample has no search index.
    search: Option<Box<dyn PassageSearch>>,
    problem: Option<String>,
}

impl Opened {
    fn sample(problem: Option<String>) -> Self {
        Self { bible: Arc::new(demo::DemoBible::kjv()), live: None, primary: demo::kjv_code(), search: None, problem }
    }
}

/// The real Bible if it can be found and opened, else the built-in sample and the reason.
fn load_bible(library: Option<&Path>, pack: Option<&Path>) -> Opened {
    let Some(found) = bible::locate(library, pack) else {
        return Opened::sample(Some("Bible not found: using a small KJV sample. Run bible-build.".into()));
    };
    let real = match bible::RealBible::open(&found.bible, found.meaning) {
        Ok(real) => real,
        Err(e) => {
            tracing::error!(target: "rhema", "cannot open {}: {e}", found.bible.display());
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
            tracing::error!(target: "rhema", "paraphrase search is off: {e}");
            None
        }
    };
    let live = Arc::new(LiveBible::new(real));
    Opened { bible: live.clone(), live: Some(live), primary, search, problem: None }
}

/// How to start. The default touches nothing outside the process.
#[derive(Default)]
pub struct Setup {
    pub with_demo: bool,
    /// Where to save; without it nothing is saved and there is no remote control.
    pub data: Option<persist::Config>,
    /// Instead of the installed Bible (tests).
    pub bible: Option<Arc<dyn BibleView + Send + Sync>>,
    /// The Bible that came with the app, and where the rest comes from.
    pub library: setup::Source,
    /// Where newer versions of Rhema come from.
    pub updates: Option<update::Config>,
    /// Starts the outputs; without it nothing is shown outside the desk.
    pub outputs: Option<StartOutputs>,
    /// The videos behind themes, for the outputs and the theme builder.
    pub videos: rhema_output::Videos,
}

type StartOutputs = Box<dyn FnOnce() -> Option<OutputsHandle>>;

fn state(setup: Setup, services: Option<(AppHandle<AppState>, Option<Listen>)>) -> AppState {
    let Setup { with_demo, data, bible, library, updates, outputs, videos } = setup;
    let no_outputs = outputs.is_some();
    let outputs = outputs.and_then(|start| start());
    let no_outputs = no_outputs && outputs.is_none();
    let sample = bible.is_none() && std::env::var_os("RHEMA_SAMPLE_BIBLE").is_some();
    let Opened { bible, live, primary, search, mut problem } = match bible {
        Some(bible) => Opened { bible, ..Opened::sample(None) },
        None if sample => Opened::sample(None),
        None => load_bible(data.as_ref().map(|d| d.dir.join(setup::FOLDER)).as_deref(), library.pack.as_deref()),
    };
    let themes: Box<dyn themes::ThemeLibrary> = match (&data, &services) {
        (Some(d), Some(_)) => Box::new(Library::new(DiskStore(d.themes.clone()), videos)),
        // Demos and snapshots keep nothing.
        _ => Box::new(Library::new(MemoryStore::default(), videos)),
    };
    let mut runner = effects::Runner {
        output: outputs.as_ref().map(OutputsHandle::sink),
        listen: None,
        persist: None,
        remote: None,
        keys: None,
        songs: None,
        setup: None,
        update: None,
    };
    if let Some((desk, listen)) = services {
        if let Some(cfg) = updates {
            runner.update = update::Update::start(cfg, desk.clone()).inspect_err(|e| tracing::error!(target: "update", "{e}")).ok();
        }
        if let Some(l) = &listen {
            l.open(bible.clone(), search);
        }
        runner.listen = listen;
        if let Some(mut cfg) = data {
            cfg.real_bible &= !sample && problem.is_none();
            cfg.more_coming = library.site.is_some() && setup::is_first(&cfg.dir.join(setup::FOLDER));
            let get = live.zip(library.site).map(|(bible, site)| setup::Config { data: cfg.dir.clone(), site, bible, listen: runner.listen.clone() });
            if let Err(e) = start_saving(&mut runner, cfg, bible.clone(), &desk) {
                tracing::error!(target: "rhema", "services did not start: {e}");
                problem = Some("Rhema could not start saving. Restart it before the service.".into());
            } else if let Some(get) = get {
                runner.setup = setup::Setup::start(get, desk).inspect_err(|e| tracing::error!(target: "setup", "{e}")).ok();
            }
        }
    }
    let services = Services {
        bible,
        effects: Box::new(runner),
        themes,
    };
    let mut s = AppState::new(Core::new(primary), services);
    themes::publish(&mut s, None);
    if let Some(msg) = problem {
        s.toast(msg);
    }
    if no_outputs {
        s.outputs.problem = Some("Outputs could not start. Restart Rhema before the service.".into());
    }
    if let Some(o) = outputs {
        let settings = o.initial_settings();
        s.outputs.control = Some(Box::new(o));
        rhema_ui::outputs::load(&mut s, settings);
    }
    if with_demo {
        demo::seed(&mut s);
    }
    s
}

fn start_saving(
    runner: &mut effects::Runner<Option<outputs::Sink>>,
    cfg: persist::Config,
    bible: Arc<dyn BibleView + Send + Sync>,
    desk: &AppHandle<AppState>,
) -> std::io::Result<()> {
    let (to_desk, jobs) = (desk.clone(), desk.clone());
    let emit: Emit =
        Arc::new(move |ev| to_desk.update(move |s, tx| rhema_ui::data::receive(s, ev, tx)));
    let on_ui =
        Box::new(move |job: Box<dyn FnOnce(&mut AppState) + Send>| jobs.update(move |s, _| job(s)));
    runner.remote = Some(Remote::start(on_ui, emit.clone(), cfg.keys.store.clone())?);
    let to_songs = desk.clone();
    let on_songs = Arc::new(move |ev| to_songs.update(move |s, _| rhema_ui::songs::receive(s, ev)));
    runner.songs = Some(Songs::start(cfg.dir.clone(), on_songs)?);
    let listen = runner.listen.clone();
    let look_again = move || listen.iter().for_each(Listen::check);
    runner.keys = Some(Keyring::start(cfg.keys.clone(), emit.clone(), look_again)?);
    runner.persist = Some(persist::Persist::start(cfg, bible, emit)?);
    Ok(())
}

fn init() -> AppState {
    state(Setup::default(), None)
}

/// The desk. `listen` starts the listening service; without it Start does nothing (tests).
pub fn app(setup: Setup, listen: impl FnOnce(AppHandle<AppState>) -> Option<Listen>) -> App<AppState> {
    let spec = AppSpec {
        min_size: Some(window::LEAST),
        fonts: theme::FONTS,
        families: theme::FAMILIES,
        poll: Some(rhema_ui::poll),
        scenes: demo_data::SCENES,
        ..AppSpec::new("Rhema", window::USUAL, init, rhema_ui::desk)
    };
    let app = App::new(spec);
    let desk = app.handle();
    let listen = listen(desk.clone());
    let ready = listen.clone();
    app.init(move || state(setup, Some((desk, listen))))
        .on_ready(move |_| {
            if let Some(l) = &ready {
                l.check();
            }
        })
        .on_key_capture(keymap::on_key)
        .on_quit(|s: &mut AppState, _: &mut Tx| {
            s.services.effects.closing();
            if let Some(o) = &mut s.outputs.control {
                o.close();
            }
        })
        .on_close_request(themes::on_close_request)
        .on_quit_request(themes::on_quit_request)
        .titlebar(Titlebar::new(56.0))
}

/// The app with its outputs. The demo's displays and feeds are not real, so it never covers
/// a screen or sends anything to the network.
fn with_outputs(setup: Setup, demo_outputs: bool, listen: impl FnOnce(AppHandle<AppState>) -> Option<Listen>) -> App<AppState> {
    let slot: outputs::rune_screens::AppSlot = Arc::new(OnceLock::new());
    let desk: outputs::rune_screens::DeskSlot = Rc::new(RefCell::new(None));
    type Listener = Box<dyn Fn()>;
    let on_displays: Rc<RefCell<Option<Listener>>> = Rc::default();
    let (app_slot, desk_slot, displays_slot) = (slot.clone(), desk.clone(), on_displays.clone());
    let videos = setup.videos.clone();
    let start = move || {
        let wake: outputs::Wake = Arc::new({
            let app = app_slot.clone();
            move || {
                if let Some(a) = app.get() {
                    a.wake();
                }
            }
        });
        let (fake_feed, settings, host): (_, _, Box<dyn outputs::ScreenHost>) = if demo_outputs {
            (Some(outputs::fake::quiet_feed()), outputs::fake::demo_settings(), Box::new(outputs::fake::demo_screens()))
        } else {
            (None, OutputSettings::default(), Box::new(RuneScreens::new(app_slot, desk_slot)))
        };
        let own = AppDirs::new(APP_ID).map(|d| d.data().join("omt"));
        let omt = rhema_output::omt_out::LoadOptions { checked_dirs: own.into_iter().collect(), ..Default::default() }.with_exe_dirs();
        let options = outputs::Options { ndi: rhema_output::LoadOptions::default().with_exe_dirs(), omt, fake_feed, settings, videos, wake };
        match OutputsHandle::start(options, host) {
            Ok(o) => {
                *displays_slot.borrow_mut() = Some(Box::new(o.display_listener()));
                Some(o)
            }
            Err(why) => {
                tracing::error!(target: "rhema", "{why}");
                None
            }
        }
    };
    let app = app(Setup { outputs: Some(Box::new(start)), ..setup }, listen)
        .on_window(move |w| {
            window::fit(w);
            *desk.borrow_mut() = Some(w.clone());
        })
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

/// Names the data folders. The app itself is `com.openbezal.rhema`, so that it takes the place of the
/// previous Rhema; its data stays apart from that one's, whose files are only read for the import.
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
        old_app: dirs
            .sibling(rhema_store::legacy::OLD_IDENTIFIER)
            .data()
            .to_owned(),
        keys: KeyStore::new(Credentials::system()),
        themes: Shelf::default(),
        microphones,
        real_bible: true,
        more_coming: false,
    })
}

/// Rune takes a snapshot at once unless `--settle` is given, and the outputs draw on threads of
/// their own: the pictures would be missing, or of the state before the scene.
fn settled(mut args: Vec<String>) -> Vec<String> {
    let snap = args.iter().any(|a| a == "--snap" || a.starts_with("--snap="));
    if snap && !args.iter().any(|a| a == "--settle") {
        args.push("--settle".into());
    }
    args
}

fn main() {
    #[cfg(windows)]
    services::windows_setup::install_if_asked();
    update::swap_if_asked();
    rhema_program::avoid_shader_cache_crash();
    let with_demo = std::env::args().any(|a| a == "--demo");
    // A scene is a picture of made-up state: no saved data over it, no ports, no microphone, and
    // no real outputs.
    let scene = std::env::args().any(|a| a == "--scene" || a.starts_with("--scene="));
    let data = data_config(with_demo || scene);
    // First, with its panic hook, so whatever goes wrong next is on record.
    let _log = data.as_ref().and_then(|d| {
        rhema_diag::init(&rhema_diag::LogConfig::new(&d.logs))
            .inspect_err(|e| eprintln!("rhema: no log file: {e}"))
            .ok()
    });
    rune::prewarm_gpu();
    // A demo keeps to the environment, like the rest of its data.
    let key = match &data {
        Some(d) => key::from(d.keys.clone()),
        None => key::from_environment(),
    };
    let deps = Deps { key, ..Deps::real() };
    let updates = data.as_ref().filter(|_| !rune::is_headless()).and_then(|_| update::Config::built_in(AppDirs::new(APP_ID)?.cache().join("updates")));
    let setup = Setup { with_demo, data, library: setup::Source::real(), updates, ..Setup::default() };
    with_outputs(setup, with_demo || scene, |desk| (!scene).then(|| Listen::new(desk, deps))).args(settled(std::env::args().skip(1).collect())).run();
}

#[cfg(test)]
mod tests;
