//! A Rhema with its own temporary folders and an in-memory credential store. Nothing here can reach
//! the operator's data, keychain or the installed app.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rhema_core::{Action, OperatorVia, PassageRef, TranslationCode, VerseLookup};
use rhema_store::Profile;
use rhema_store::profile::{OpenOutcome, PROFILE_FILE, Snapshot};
use rhema_ui::data::Dialog;
use rhema_ui::{AppState, BibleView, dispatch};
use rune::credentials::Credentials;
use rune::{Env, Runtime};
use tempfile::TempDir;

use crate::demo::DemoBible;
use crate::services::keys::KeyStore;
use crate::services::persist::Config;
use crate::services::themes::disk::Shelf;

/// The sample text under three translation codes.
struct ThreeBibles(DemoBible);

pub fn code(c: &str) -> TranslationCode {
    TranslationCode::new(c).unwrap()
}

impl VerseLookup for ThreeBibles {
    fn text(&self, c: &TranslationCode, r: PassageRef) -> Option<Arc<str>> {
        let kjv = self.0.text(&code("KJV"), r)?;
        self.has_translation(c).then(|| format!("{c}: {kjv}").into())
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.0.max_verse(book, chapter)
    }
    fn has_translation(&self, c: &TranslationCode) -> bool {
        self.translations().contains(c)
    }
}

impl BibleView for ThreeBibles {
    fn translations(&self) -> Vec<TranslationCode> {
        ["KJV", "ESV", "NIV"].map(code).to_vec()
    }
    fn keyword_search(&self, _: &TranslationCode, q: &str, n: usize) -> Vec<PassageRef> {
        self.0.keyword_search(&code("KJV"), q, n)
    }
}

pub struct Home {
    dir: TempDir,
    pub keys: Credentials,
}

impl Home {
    pub fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap(), keys: Credentials::memory() }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn data(&self) -> PathBuf {
        self.path("data")
    }

    pub fn old_app(&self) -> PathBuf {
        self.path("old")
    }

    pub fn config(&self) -> Config {
        Config {
            dir: self.data(),
            logs: self.path("logs"),
            old_app: self.old_app(),
            keys: KeyStore::with_environment(self.keys.clone(), || None),
            themes: Shelf::default(),
            microphones: || vec!["MacBook Pro Microphone".into()],
            real_bible: true,
            more_coming: false,
        }
    }

    /// Opens Rhema, without waiting for anything saved.
    pub fn open(&self) -> Runtime<AppState> {
        let setup = crate::Setup {
            data: Some(self.config()),
            bible: Some(Arc::new(ThreeBibles(DemoBible::kjv()))),
            ..Default::default()
        };
        let mut rt = crate::app(setup, |_| None).headless_runtime((1512.0, 945.0), Env::new(true, 1.0));
        super::settle(&mut rt);
        rt
    }

    /// Opens Rhema and waits for its settings.
    pub fn launch(&self) -> Runtime<AppState> {
        let mut rt = self.open();
        until(&mut rt, "settings", |s| s.ui.data.loaded);
        rt
    }

    pub fn profile(&self) -> Snapshot {
        match Profile::open(&self.data().join(PROFILE_FILE)) {
            OpenOutcome::Ready(p) => p.read().unwrap(),
            other => panic!("{other:?}"),
        }
    }
}

/// Draws frames until `ready`, as the window would while services work.
pub fn until(rt: &mut Runtime<AppState>, what: &str, ready: impl Fn(&AppState) -> bool) {
    let start = Instant::now();
    while !ready(&rt.state) {
        assert!(start.elapsed() < Duration::from_secs(40), "waited too long for: {what}; on screen: {:?}", rt.state.ui.data.dialog());
        std::thread::sleep(Duration::from_millis(2));
        rt.frame(1.0 / 60.0);
    }
    super::settle(rt);
}

/// Draws frames for `ms` of real time.
pub fn pass(rt: &mut Runtime<AppState>, ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        std::thread::sleep(Duration::from_millis(5));
        rt.frame(0.005);
    }
}

pub fn act(rt: &mut Runtime<AppState>, a: Action) {
    rt.update(|s, _| {
        dispatch(s, a, OperatorVia::Ui);
    });
    super::settle(rt);
}

pub fn quit(mut rt: Runtime<AppState>) {
    rt.state.services.effects.closing();
}

/// The process dies: no quit, no last flush of anything the services had not been told about.
pub fn crash(rt: Runtime<AppState>) {
    drop(rt);
}

pub fn dialog(s: &AppState) -> Option<&'static str> {
    s.ui.data.dialog().map(|d| match d {
        Dialog::Import { .. } => "import",
        Dialog::ImportSummary(_) => "summary",
        Dialog::ChooseTranslation { .. } => "choose",
        Dialog::NewSession(_) => "new session",
        Dialog::Recovery(_) => "recovery",
        Dialog::ResetSettings => "reset",
    })
}

pub fn toast(s: &AppState) -> &str {
    s.ui.toast.as_ref().map_or("", |t| &t.text)
}
