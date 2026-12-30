//! Watches the services on its own thread and tells the desk what changed, in plain words.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use rhema_core::{OutputId, OutputKind, OutputSettings, OutputState};
use rhema_output::{OutputService, OutputStatus, SinkState};
use rhema_ui::outputs::{OutputEvent, OutputReport, Parts, PreviewInfo};
use rune::Pixels;

use super::{Wake, desk_id};
use super::lane::Errors;
use super::screens::{ScreenState, ScreenStates};

/// Receivers come and go without telling anyone, so look this often.
const EVERY: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Rung {
    now: bool,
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
}

struct Watcher {
    live: Arc<OutputService>,
    preview: Arc<OutputService>,
    errors: Errors,
    screens: ScreenStates,
    settings: Arc<Mutex<OutputSettings>>,
    news: Sender<OutputEvent>,
    wake: Wake,
}

/// What the desk was last told.
#[derive(Clone, Default, PartialEq)]
struct Told {
    reports: BTreeMap<OutputId, OutputReport>,
    audience: bool,
    problem: Option<String>,
    parts: (rhema_core::PresentRev, Parts),
    preview: PreviewInfo,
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
    } else if e.contains("already used by another output") {
        "Another output is still using this name."
    } else {
        return format!("This output stopped working: {line}");
    };
    words.into()
}

fn state(id: OutputId, kind: OutputKind, sink: Option<&OutputStatus>, w: &Watcher) -> OutputState {
    if let Some(e) = w.errors.lock().get(&id) {
        return OutputState::Error(plain(e));
    }
    let screen = if kind == OutputKind::Display { w.screens.lock().get(&id).cloned() } else { None };
    match (sink.map(|s| &s.state), screen) {
        (Some(SinkState::Error(e)), _) => OutputState::Error(plain(e)),
        (_, Some(ScreenState::Failed(why))) => OutputState::Error(why),
        (_, Some(ScreenState::Waiting)) => OutputState::WaitingForDisplay,
        (Some(SinkState::Live), _) => OutputState::Live,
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
                let sink = sinks.iter().find(|s| s.id == o.id);
                let receivers = if o.kind == OutputKind::Ndi { sink.and_then(|s| s.stats.connections) } else { None };
                (o.id, OutputReport { state: state(o.id, o.kind, sink, self), receivers, cut_off: health.cut_off.contains(&o.id) })
            })
            .collect();
        // The steps follow the outputs that are running. While none is, they follow the one on
        // the desk, so that a verse can be tried out; nobody else sees it.
        let running: Vec<OutputId> =
            reports.iter().filter(|(_, r)| matches!(r.state, OutputState::Live | OutputState::Opening)).map(|(id, _)| *id).collect();
        let shown = settings.monitored().map(|o| o.id).filter(|_| running.is_empty());
        let (now, ahead) = (self.live.parts(), self.preview.parts());
        let live = running.iter().map(|id| (*id, now.of(*id))).chain(shown.map(|id| (id, now.of(desk_id(id))))).collect();
        let next = running.iter().copied().chain(shown).map(|id| (id, ahead.of(id))).collect();
        Told {
            reports,
            audience: self.live.has_audience(),
            problem: health.problem.map(|p| p.message().to_owned()),
            parts: (now.rev, Parts(live)),
            preview: PreviewInfo { parts: Parts(next), cut_off: !self.preview.health().cut_off.is_empty() },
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
        if old.parts != new.parts {
            news.push(OutputEvent::Parts { rev: new.parts.0, parts: new.parts.1.clone() });
        }
        if old.preview != new.preview {
            news.push(OutputEvent::PreviewInfo(new.preview.clone()));
        }
        if new.recoveries > old.recoveries && new.problem.is_none() {
            news.push(OutputEvent::Notice("Drawing failed for a moment and was started again.".into()));
        }
        if !news.is_empty() {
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
            }
            let now = self.look();
            if now != told {
                self.tell(&told, &now);
                told = now;
            }
        }
    }
}

impl Status {
    pub fn start(bell: Bell, live: Arc<OutputService>, preview: Arc<OutputService>, errors: Errors, screens: ScreenStates, news: Sender<OutputEvent>, wake: Wake) -> std::io::Result<Status> {
        let settings = Arc::new(Mutex::new(OutputSettings { outputs: vec![], monitor: None }));
        let watcher = Watcher { live, preview, errors, screens, settings: settings.clone(), news, wake };
        let mine = bell.clone();
        let thread = std::thread::Builder::new().name("rhema-out-status".into()).spawn(move || watcher.run(&mine))?;
        Ok(Status { bell, thread: Some(thread), settings, preview: Mutex::new(None), displays_changed: Arc::default() })
    }

    pub fn outputs(&self, settings: &OutputSettings) {
        *self.settings.lock() = settings.clone();
        self.bell.ring();
    }

    pub fn ring(&self) -> Arc<dyn Fn() + Send + Sync> {
        let bell = self.bell.clone();
        Arc::new(move || bell.ring())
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
