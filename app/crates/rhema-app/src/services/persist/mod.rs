//! Saved settings and the session journal (06-data §1.6–1.8, 05 §1.7). One thread owns both
//! databases; the UI thread only sends it what changed.

mod actor;
mod entries;
mod files;
mod old_app;
mod prefs;
mod sessions;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use rhema_core::feeds::Card;
use rhema_core::{Core, Effect, Millis, QueueItem};
use rhema_store::journal::{EventKind, Pending};
use rhema_ui::BibleView;
use rhema_ui::data::DataRequest;
use rhema_ui::settings::Options;
use serde_json::Value;

use super::Emit;
use super::keys::KeyStore;
use super::themes::disk::Shelf;
use prefs::Prefs;

/// How long the app waits at quit for the last writes.
const QUIT_WAIT: Duration = Duration::from_secs(2);

/// Everything outside the process that saving touches. Tests point all of it at temporary places.
#[derive(Clone)]
pub struct Config {
    /// Holds `profile.sqlite3` and `journal.sqlite3`.
    pub dir: PathBuf,
    pub logs: PathBuf,
    /// The previous app's data folder; only ever read.
    pub old_app: PathBuf,
    pub keys: KeyStore,
    /// The themes in memory, shared with the theme library.
    pub themes: Shelf,
    /// Names of the connected microphones.
    pub microphones: fn() -> Vec<String>,
    /// False on the built-in sample Bible: its one translation says nothing about the saved choice.
    pub real_bible: bool,
    /// First start: the other translations are still being fetched.
    pub more_coming: bool,
}

enum Msg {
    Prefs(Prefs),
    /// Journal entries made under this session revision.
    Journal { rev: u64, items: Vec<Pending> },
    /// `Core` began a new session.
    Reset(u64),
    Request(DataRequest),
    /// The themes on the shelf changed.
    Themes,
    Diagnostics {
        path: PathBuf,
        status: Value,
    },
    Quit(SyncSender<()>),
}

/// What was last sent, to send only what changed.
#[derive(Default)]
struct Seen {
    prefs: Option<Prefs>,
    queue: Vec<QueueItem>,
    direct: Vec<Card>,
    paraphrases: Vec<Card>,
    shown: entries::Shown,
}

/// The UI thread's end.
pub struct Persist {
    tx: Option<Sender<Msg>>,
    thread: Option<JoinHandle<()>>,
    bible: Arc<dyn BibleView + Send + Sync>,
    seen: Seen,
    /// Saved settings that `Core` does not hold.
    options: Options,
    /// Saved preferences are in `Core`, so what it holds now is worth saving.
    armed: bool,
    /// A new session just began: what is on the desk belongs to nobody.
    fresh: bool,
    rev: u64,
}

impl Persist {
    pub fn start(cfg: Config, bible: Arc<dyn BibleView + Send + Sync>, emit: Emit) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let for_actor = bible.clone();
        let thread = std::thread::Builder::new()
            .name("persist".into())
            .spawn(move || actor::run(cfg, for_actor, emit, &rx))?;
        Ok(Self {
            tx: Some(tx),
            thread: Some(thread),
            bible,
            seen: Seen::default(),
            options: Options::default(),
            armed: false,
            fresh: false,
            rev: 0,
        })
    }

    fn send(&self, m: Msg) {
        if let Some(tx) = &self.tx {
            // The thread only ends after `Quit` or on a panic, which is in the log.
            let _ = tx.send(m);
        }
    }

    pub fn effect(&mut self, e: &Effect) {
        match e {
            Effect::Journal { segment, session } => {
                let items = vec![Pending::Segment(entries::segment(segment))];
                self.send(Msg::Journal { rev: session.0, items });
            }
            Effect::SessionReset(rev) => {
                self.rev = rev.0;
                self.fresh = true;
                self.send(Msg::Reset(rev.0));
            }
            _ => {}
        }
    }

    pub fn settled(&mut self, core: &Core, now: Millis) {
        if self.armed {
            let prefs = Prefs::of(core, &self.options);
            if self.seen.prefs.as_ref() != Some(&prefs) {
                self.send(Msg::Prefs(prefs.clone()));
                self.seen.prefs = Some(prefs);
            }
        }
        let shown = entries::shown(core);
        let (queue, direct, paraphrases, live) = (
            self.seen.queue != core.queue,
            self.seen.direct != core.feeds.direct,
            self.seen.paraphrases != core.feeds.paraphrases,
            self.seen.shown != shown,
        );
        if !(queue || direct || paraphrases || live) {
            self.fresh = false;
            return;
        }
        if !std::mem::take(&mut self.fresh) {
            let mut items = Vec::new();
            let clock = entries::Clock::at(now);
            let mut event = |kind, payload| {
                items.push(Pending::Event { kind, wall_at: rhema_store::clock::now(), payload });
            };
            let bible = &*self.bible;
            if live {
                let (kind, entry) = entries::live(core, &shown);
                event(kind, entry);
            }
            if queue {
                event(EventKind::QueueSnapshot, entries::queue(core, bible, clock));
            }
            if direct {
                event(EventKind::DetectionsSnapshot, entries::direct(core, bible, clock));
            }
            if paraphrases {
                event(EventKind::SuggestionsSnapshot, entries::paraphrases(core, bible, clock));
            }
            self.send(Msg::Journal { rev: self.rev, items });
        }
        if queue {
            self.seen.queue.clone_from(&core.queue);
        }
        if direct {
            self.seen.direct.clone_from(&core.feeds.direct);
        }
        if paraphrases {
            self.seen.paraphrases.clone_from(&core.feeds.paraphrases);
        }
        self.seen.shown = shown;
    }

    /// `status` is what `/status` shows, for the diagnostics file.
    pub fn request(&mut self, req: DataRequest, status: impl FnOnce() -> Value) {
        match req {
            DataRequest::PreferencesArrived => {
                self.armed = true;
                self.seen.prefs = None;
            }
            DataRequest::Options { options, .. } => self.options = options,
            DataRequest::ExportDiagnostics(path) => self.send(Msg::Diagnostics {
                path,
                status: status(),
            }),
            req => {
                if req == DataRequest::SessionKept {
                    // Put the desk as it stands into the session that was just opened.
                    self.seen = Seen { prefs: self.seen.prefs.take(), ..Seen::default() };
                }
                self.send(Msg::Request(req));
            }
        }
    }

    pub fn themes(&self) {
        self.send(Msg::Themes);
    }

    /// Writes everything out. Gives up after [`QUIT_WAIT`] so a stuck disk cannot hold the app open.
    pub fn close(&mut self) {
        let (done, wait) = mpsc::sync_channel(1);
        self.send(Msg::Quit(done));
        if wait.recv_timeout(QUIT_WAIT) == Err(mpsc::RecvTimeoutError::Timeout) {
            tracing::warn!(target: "rhema::persist", "still writing at quit");
            self.thread = None;
        }
        self.tx = None;
    }
}

impl Drop for Persist {
    fn drop(&mut self) {
        // Without `close` this is what a crash leaves behind, less the settings still waiting.
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
