//! Watches the services on its own thread and tells the desk what changed, in plain words.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use rhema_core::{OutputId, OutputKind, OutputSettings, OutputState};
use rhema_output::{OutputService, OutputStatus, Parts, SinkState};
use rhema_ui::outputs::{OutputEvent, OutputReport};
use rune::Pixels;

use super::Wake;
use super::lane::Errors;
use super::screens::{ScreenState, ScreenStates};

/// Receivers come and go without telling anyone, so look this often.
const EVERY: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Rung {
    now: bool,
    /// The thread is looking, for a ring it has already taken.
    looking: bool,
    wake_at: Option<Instant>,
    stop: bool,
}

/// Rung when something changed; the status thread looks at once.
#[derive(Clone, Default)]
pub struct Bell(Arc<(Mutex<Rung>, Condvar)>);

impl Bell {
    pub fn ring(&self) {
        self.0.0.lock().now = true;
        self.0.1.notify_all();
    }
    fn change(&self, f: impl FnOnce(&mut Rung)) {
        f(&mut self.0.0.lock());
        self.0.1.notify_all();
    }
}

pub struct Status {
    bell: Bell,
    thread: Option<JoinHandle<()>>,
    settings: Arc<Mutex<OutputSettings>>,
    pub preview: Mutex<Option<Pixels>>,
    displays_changed: Arc<AtomicBool>,
    unheard: Arc<AtomicUsize>,
    receivers: Receivers,
}

/// The receivers the desk was last told of.
type Receivers = Arc<Mutex<BTreeMap<OutputId, Option<u32>>>>;

struct Watcher {
    live: Arc<OutputService>,
    preview: Arc<OutputService>,
    errors: Errors,
    screens: ScreenStates,
    settings: Arc<Mutex<OutputSettings>>,
    news: Sender<OutputEvent>,
    /// News the desk has not taken yet.
    unheard: Arc<AtomicUsize>,
    receivers: Receivers,
    wake: Wake,
}

/// What the desk was last told.
#[derive(Clone, Default, PartialEq)]
struct Told {
    reports: BTreeMap<OutputId, OutputReport>,
    audience: bool,
    problem: Option<String>,
    /// What was last split, for the screen and for Preview.
    split: (Parts, Parts),
    preview_cut_off: bool,
    recoveries: u64,
}

/// An error from the output service, for the operator.
pub fn plain(e: &str) -> String {
    let line = e.lines().next().unwrap_or_default().trim_end_matches(':');
    let words = if e.contains("NDI runtime not found") {
        "NDI is not installed on this computer. Install NDI Tools from ndi.video, then choose Try again."
    } else if e.contains("failed to initialise") {
        "NDI could not start on this computer."
    } else if e.contains("NDIlib_send_create") {
        "NDI could not start this feed. Check the network and firewall, then choose Try again."
    } else if e.contains("OMT runtime not found") {
        "OMT is missing from this copy of Rhema. Use NDI for now."
    } else if e.contains("OMT source") {
        "OMT could not start this feed. Check the network and firewall, then choose Try again."
    } else if e.contains("already used by another output") {
        "Another output is still using this name."
    } else {
        return format!("This output stopped working: {line}");
    };
    words.into()
}

/// `drawn`: the output and its tile on the desk have a picture. Until then it is starting, even
/// when its sender is open: a black tile must never pass for a working output.
fn state(id: OutputId, kind: OutputKind, sink: Option<&OutputStatus>, drawn: bool, w: &Watcher) -> OutputState {
    if let Some(e) = w.errors.lock().get(&id) {
        return OutputState::Error(plain(e));
    }
    let screen = if kind == OutputKind::Display { w.screens.lock().get(&id).cloned() } else { None };
    match (sink.map(|s| &s.state), screen) {
        (Some(SinkState::Error(e)), _) => OutputState::Error(plain(e)),
        (_, Some(ScreenState::Failed(why))) => OutputState::Error(why),
        (_, Some(ScreenState::Waiting)) => OutputState::WaitingForDisplay,
        (Some(SinkState::Live), _) if drawn => OutputState::Live,
        _ => OutputState::Opening,
    }
}

impl Watcher {
    fn look(&self) -> Told {
        let (sinks, health) = (self.live.status(), self.live.health());
        let settings = self.settings.lock().clone();
        let reports: BTreeMap<OutputId, OutputReport> = settings
            .outputs
            .iter()
            .filter(|o| o.enabled)
            .map(|o| {
                let of = |id| sinks.iter().find(|s| s.id == id);
                let (sink, tile) = (of(o.id), of(super::desk_id(o.id)));
                let drawn = [sink, tile].iter().all(|s| s.is_some_and(|s| s.stats.last_rev.is_some()));
                let receivers = if o.kind.is_feed() { sink.and_then(|s| s.stats.connections) } else { None };
                (o.id, OutputReport { state: state(o.id, o.kind, sink, drawn, self), receivers, cut_off: health.cut_off.contains(&o.id) })
            })
            .collect();
        Told {
            reports,
            audience: self.live.has_audience(),
            problem: health.problem.map(|p| p.message().to_owned()).or_else(|| health.video.as_ref().map(|(theme, p)| format!("{theme}: {}", p.message()))),
            split: (self.live.parts(), self.preview.parts()),
            preview_cut_off: !self.preview.health().cut_off.is_empty(),
            recoveries: health.recoveries,
        }
    }

    fn tell(&self, old: &Told, new: &Told) {
        let mut news = Vec::new();
        if old.reports != new.reports {
            news.push(OutputEvent::Status(new.reports.clone()));
        }
        if old.audience != new.audience {
            news.push(OutputEvent::Audience(new.audience));
        }
        if old.problem != new.problem {
            news.push(OutputEvent::Problem(new.problem.clone()));
        }
        if old.split != new.split {
            news.push(OutputEvent::Split);
        }
        if old.preview_cut_off != new.preview_cut_off {
            news.push(OutputEvent::PreviewCutOff(new.preview_cut_off));
        }
        if new.recoveries > old.recoveries && new.problem.is_none() {
            news.push(OutputEvent::Notice("Drawing failed for a moment and was started again.".into()));
        }
        if !news.is_empty() {
            self.unheard.fetch_add(news.len(), Relaxed);
            for n in news {
                let _ = self.news.send(n);
            }
            (self.wake)();
        }
    }

    fn run(self, bell: &Bell) {
        let mut told = Told::default();
        loop {
            {
                let mut b = bell.0.0.lock();
                let next_look = Instant::now() + EVERY;
                while !b.now && !b.stop && Instant::now() < next_look {
                    if b.wake_at.is_some_and(|t| Instant::now() >= t) {
                        b.wake_at = None;
                        drop(b);
                        (self.wake)();
                        b = bell.0.0.lock();
                        continue;
                    }
                    let until = b.wake_at.map_or(next_look, |t| t.min(next_look));
                    bell.0.1.wait_until(&mut b, until);
                }
                if b.stop {
                    return;
                }
                b.now = false;
                b.looking = true;
            }
            let now = self.look();
            if now != told {
                self.tell(&told, &now);
                *self.receivers.lock() = now.reports.iter().map(|(id, r)| (*id, r.receivers)).collect();
                told = now;
            }
            bell.0.0.lock().looking = false;
        }
    }
}

impl Status {
    pub fn start(bell: Bell, live: Arc<OutputService>, preview: Arc<OutputService>, errors: Errors, screens: ScreenStates, news: Sender<OutputEvent>, wake: Wake) -> std::io::Result<Status> {
        let settings = Arc::new(Mutex::new(OutputSettings { outputs: vec![], ..OutputSettings::default() }));
        let (unheard, receivers) = (Arc::new(AtomicUsize::new(0)), Receivers::default());
        let watcher = Watcher { live, preview, errors, screens, settings: settings.clone(), news, unheard: unheard.clone(), receivers: receivers.clone(), wake };
        let mine = bell.clone();
        let thread = std::thread::Builder::new().name("rhema-out-status".into()).spawn(move || watcher.run(&mine))?;
        Ok(Status { bell, thread: Some(thread), settings, preview: Mutex::new(None), displays_changed: Arc::default(), unheard, receivers })
    }

    pub fn outputs(&self, settings: &OutputSettings) {
        *self.settings.lock() = settings.clone();
        self.bell.ring();
    }

    pub fn ring(&self) -> Arc<dyn Fn() + Send + Sync> {
        let bell = self.bell.clone();
        Arc::new(move || bell.ring())
    }

    /// The desk took one piece of news.
    pub fn heard(&self) {
        self.unheard.fetch_sub(1, Relaxed);
    }

    /// Whether the desk knows everything there is to know.
    pub fn is_heard(&self) -> bool {
        let b = self.bell.0.0.lock();
        !b.now && !b.looking && self.unheard.load(Relaxed) == 0
    }

    /// Whether the desk was told how many receivers `id` has now. They are only looked at now and then.
    pub fn knows_receivers(&self, id: OutputId, now: Option<u32>) -> bool {
        self.receivers.lock().get(&id).is_none_or(|told| *told == now)
    }

    /// Wake the desk after `d`.
    pub fn wake_after(&self, d: Duration) {
        self.bell.change(|b| b.wake_at = Some(Instant::now() + d));
    }

    pub fn displays_flag(&self) -> Arc<AtomicBool> {
        self.displays_changed.clone()
    }

    pub fn take_displays_changed(&self) -> bool {
        self.displays_changed.swap(false, Relaxed)
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        self.bell.change(|b| b.stop = true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
