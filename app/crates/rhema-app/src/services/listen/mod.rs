//! Listening: microphone → transcription → transcript → detection → cards (ARCH §5).
//!
//! Three threads, each owning its own state:
//! - `rhema-listen` ([`engine`]) opens the microphone and runs the transcription provider;
//! - `rhema-detect` ([`detect`]) finds references and follows a reading;
//! - `rhema-search` ([`search`]) looks up quotations on its own database connection.
//!
//! What was heard goes to `Core` first ([`desk`]) and from there to the detector, stamped with what
//! the operator had on screen at that moment, so a slow detection cannot undo a later decision.

mod desk;
mod detect;
mod engine;
pub mod key;
pub mod search;
mod wording;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use rhema_audio::{Backend, CaptureConfig, CpalBackend};
use rhema_core::{Effect, LiveContent, Passage, ProgramState, RunId, VerseLookup};
use rhema_detect::PassageSearch;
use rhema_stt::{DeepgramProvider, RunToken, SttProvider};
use rhema_ui::AppState;
use rune::AppHandle;

/// How service threads reach the desk.
type Desk = AppHandle<AppState>;
type Bible = Arc<dyn VerseLookup + Send + Sync>;

/// Work waiting for the detector. Speech arrives a few times a second and takes about a
/// millisecond, so this only fills if the detector is stuck.
const DETECT_QUEUE: usize = 1024;

/// What listening needs from the outside; tests replace all of it.
pub struct Deps<B: Backend> {
    pub backend: B,
    pub capture: CaptureConfig,
    pub provider: Arc<dyn SttProvider>,
    pub key: key::KeySource,
}

impl Deps<CpalBackend> {
    /// The computer's microphones and Deepgram.
    pub fn real() -> Self {
        Self {
            backend: CpalBackend,
            capture: CaptureConfig::default(),
            provider: Arc::new(DeepgramProvider::new()),
            key: key::from_environment(),
        }
    }
}

/// The running service. Clones share it; dropping the last one stops everything.
#[derive(Clone)]
pub struct Listen(Arc<Inner>);

struct Inner {
    desk: Desk,
    engine: flume::Sender<engine::Command>,
    detect: flume::Sender<detect::Work>,
    /// Taken by [`Listen::open`].
    detect_work: Mutex<Option<flume::Receiver<detect::Work>>>,
    /// Cancels the latest run asked for.
    current: Mutex<Option<RunToken>>,
    last_run: AtomicU64,
    /// The verse last seen on screen, to notice when the operator presents another.
    on_screen: Mutex<Option<Passage>>,
}

/// No panic can leave these small values half-changed, so a poisoned lock is still good.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Listen {
    /// Starts the listening thread. The microphone stays closed until listening is asked for.
    pub fn new<B: Backend>(desk: Desk, deps: Deps<B>) -> Self {
        let (detect, detect_work) = flume::bounded(DETECT_QUEUE);
        Self(Arc::new(Inner {
            engine: engine::spawn(deps, desk.clone(), detect.clone()),
            desk,
            detect,
            detect_work: Mutex::new(Some(detect_work)),
            current: Mutex::new(None),
            last_run: AtomicU64::new(0),
            on_screen: Mutex::new(None),
        }))
    }

    /// Starts detection against `bible`. Without `search` there are no paraphrases.
    pub fn open(&self, bible: Bible, search: Option<Box<dyn PassageSearch>>) {
        let Some(work) = lock(&self.0.detect_work).take() else { return };
        let jobs = search.map(|s| search::spawn(s, bible.clone(), self.0.desk.clone()));
        detect::spawn(work, bible, jobs, self.0.desk.clone());
    }

    /// Finds out whether listening could start, for the desk to say why not.
    pub fn check(&self) {
        let _ = self.0.engine.send(engine::Command::Check);
    }

    /// Runs the effects that concern listening. Called on the UI thread; never blocks.
    pub fn effect(&self, e: &Effect) {
        match e {
            Effect::Listen(true) => {
                // The run is stamped from `Core`, which is free again once this effect returns.
                let inner = Arc::downgrade(&self.0);
                self.0.desk.update(move |s, _| {
                    if let Some(inner) = Weak::upgrade(&inner) {
                        inner.begin(s);
                    }
                });
            }
            Effect::Listen(false) => self.0.cancel(),
            Effect::SessionReset(session) => {
                self.0.cancel();
                self.0.send(detect::Work::Reset(*session));
            }
            Effect::ReadingStop => self.0.send(detect::Work::StopReading),
            Effect::Render(p) => self.0.rendered(p),
            // `DetectThreshold` needs nothing here: every transcript carries the current one.
            _ => {}
        }
    }
}

impl Inner {
    fn send(&self, w: detect::Work) {
        detect::send(&self.detect, w);
    }

    fn cancel(&self) {
        if let Some(token) = lock(&self.current).take() {
            token.cancel();
        }
    }

    fn begin(&self, s: &mut AppState) {
        // Stopped again before this ran, or a start is already under way.
        if !s.core.listening || s.listening.run.is_some() {
            return;
        }
        let before = self.last_run.load(Ordering::Relaxed).max(s.core.run.map_or(0, |r| r.0));
        let run = RunId(before + 1);
        self.last_run.store(run.0, Ordering::Relaxed);
        let token = RunToken::new(run);
        if let Some(old) = lock(&self.current).replace(token.clone()) {
            old.cancel();
        }
        s.listening.run = Some(run);
        let heard = &s.core.feeds.transcript;
        let last = heard.finals.iter().chain(&heard.partial).map(|seg| seg.utterance).max();
        let _ = self.engine.send(engine::Command::Start(engine::Start {
            token,
            session: s.core.session,
            meter: s.listening.meter.clone(),
            first_utterance: last.map_or(1, |u| u + 1),
        }));
    }

    /// The operator presenting a verse is where a reading is followed from (DET-80).
    fn rendered(&self, p: &ProgramState) {
        let passage = match &p.live.content {
            LiveContent::Scripture { passage, .. } => Some(*passage),
            LiveContent::Cleared(_) => None,
        };
        let before = std::mem::replace(&mut *lock(&self.on_screen), passage);
        if let Some(passage) = passage.filter(|_| p.live.by_operator && passage != before) {
            self.send(detect::Work::OperatorPresent(passage));
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel();
    }
}
