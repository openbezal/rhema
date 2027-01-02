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
mod mic;
pub mod search;
mod wording;

#[cfg(test)]
pub(crate) use desk::heard as hear;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use rhema_audio::{Backend, CaptureConfig, CpalBackend};
use rhema_core::{Effect, Feeds, LiveContent, Passage, ProgramState, RunId, VerseLookup};
use rhema_detect::PassageSearch;
use rhema_stt::{DeepgramProvider, RunToken, SttProvider};
use rhema_ui::AppState;
use rhema_ui::settings::{MicOptions, MicTest};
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
    engine: engine::Ends,
    detect: flume::Sender<detect::Work>,
    /// Taken by [`Listen::open`].
    detect_work: Mutex<Option<flume::Receiver<detect::Work>>>,
    /// Cancels the latest run asked for.
    current: Mutex<Option<RunToken>>,
    /// Tells the search thread to get ready, or gives it a new Bible to search.
    search: flume::Sender<search::Order>,
    search_orders: flume::Receiver<search::Order>,
    /// Cancels the microphone test in Settings.
    test: Mutex<Option<RunToken>>,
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
        let (search, search_orders) = flume::unbounded();
        Self(Arc::new(Inner {
            engine: engine::spawn(deps, desk.clone(), detect.clone()),
            desk,
            detect,
            detect_work: Mutex::new(Some(detect_work)),
            current: Mutex::new(None),
            search,
            search_orders,
            test: Mutex::new(None),
            last_run: AtomicU64::new(0),
            on_screen: Mutex::new(None),
        }))
    }

    /// Starts detection against `bible`. Without `search` there are no paraphrases.
    pub fn open(&self, bible: Bible, search: Option<Box<dyn PassageSearch>>) {
        let Some(work) = lock(&self.0.detect_work).take() else { return };
        let jobs = search.map(|s| search::spawn(s, self.0.search_orders.clone(), bible.clone(), self.0.desk.clone()));
        detect::spawn(work, bible, jobs, self.0.desk.clone());
    }

    /// Searches with `search` from now on: more Bibles or the model arrived.
    pub fn use_search(&self, search: search::Search) {
        let _ = self.0.search.send(search::Order::Use(search));
    }

    /// Finds out whether listening could start, for the desk to say why not.
    pub fn check(&self) {
        let _ = self.0.engine.commands.send(engine::Command::Check);
    }

    /// The operator's microphone choices. Volume and channel apply at once, the rest at the next start.
    pub fn set_mic(&self, m: MicOptions) {
        self.0.engine.mic.send_replace(m);
    }

    /// Lists the microphones for Settings.
    pub fn microphones(&self) {
        let _ = self.0.engine.settings.send(mic::Side::Microphones);
    }

    /// Asks the provider about the key, for Settings.
    pub fn check_key(&self) {
        let _ = self.0.engine.settings.send(mic::Side::CheckKey);
    }

    /// Opens the microphone for its level only (STT-17), or closes it again.
    pub fn test(&self, on: bool) {
        self.0.stop_test();
        if on {
            let inner = Arc::downgrade(&self.0);
            self.0.desk.update(move |s, _| {
                if let Some(inner) = Weak::upgrade(&inner) {
                    inner.begin_test(s);
                }
            });
        }
    }

    /// Runs the effects that concern listening. Called on the UI thread; never blocks.
    pub fn effect(&self, e: &Effect) {
        match e {
            Effect::Listen(true) => {
                self.0.stop_test();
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

/// The number for the next line heard. Lines brought back from an earlier session are numbered from
/// the top down, and are not counted on from: there is nothing above them.
fn next_utterance(feeds: &Feeds) -> u64 {
    let lines = [&feeds.transcript, &feeds.sung].into_iter().flat_map(|t| t.finals.iter().chain(&t.partial));
    lines.map(|l| l.utterance).filter(|u| *u < u64::MAX / 2).max().unwrap_or(0) + 1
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

    fn stop_test(&self) {
        if let Some(token) = lock(&self.test).take() {
            token.cancel();
        }
    }

    fn begin_test(&self, s: &mut AppState) {
        let ui = &mut s.ui.settings;
        if ui.test != MicTest::Opening {
            return;
        }
        if s.core.listening || s.core.run.is_some() {
            ui.test = MicTest::Failed("Stop listening to test the microphone.".into());
            return;
        }
        let token = RunToken::new(RunId(ui.test_id));
        if let Some(old) = lock(&self.test).replace(token.clone()) {
            old.cancel();
        }
        let _ = self.engine.settings.send(mic::Side::Test(mic::Test {
            token,
            meter: ui.meter.clone(),
        }));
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
        if s.core.desk == rhema_core::Desk::Bible {
            let _ = self.search.send(search::Order::GetReady);
        }
        let _ = self
            .engine
            .commands
            .send(engine::Command::Start(engine::Start {
                token,
                session: s.core.session,
                meter: s.listening.meter.clone(),
                first_utterance: next_utterance(&s.core.feeds),
            }));
    }

    /// The operator presenting a verse is where a reading is followed from (DET-80).
    fn rendered(&self, p: &ProgramState) {
        // A song put up since, on another output, leaves the verse where it is.
        let verse = p.verse();
        let passage = match &verse.content {
            LiveContent::Scripture { passage, .. } => Some(*passage),
            LiveContent::Song(_) | LiveContent::Cleared(_) => None,
        };
        let before = std::mem::replace(&mut *lock(&self.on_screen), passage);
        if let Some(passage) = passage.filter(|_| verse.by_operator && passage != before) {
            self.send(detect::Work::OperatorPresent(passage));
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.stop_test();
        self.cancel();
    }
}

#[cfg(test)]
mod numbering {
    use super::*;

    #[test]
    fn lines_from_an_earlier_session_are_not_counted_on_from() {
        let line = |utterance| rhema_core::Segment { utterance, text: "words".into(), start_ms: 0, end_ms: 0, replayed: false };
        let mut feeds = Feeds::default();
        assert_eq!(next_utterance(&feeds), 1);
        feeds.transcript.finals.extend([line(u64::MAX - 1), line(u64::MAX)]);
        assert_eq!(next_utterance(&feeds), 1);
        feeds.sung.finals.push_back(line(7));
        assert_eq!(next_utterance(&feeds), 8);
    }
}
