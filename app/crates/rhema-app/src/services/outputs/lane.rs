//! One worker thread per output. Starting and stopping an output blocks (an NDI sender is joined
//! and destroyed), so it never runs on the UI thread, and a slow one never holds up the others.
//! Only the latest wish for an output counts.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use rhema_output::{OutputConfig, OutputError, OutputId, OutputKind, OutputService};

/// What an output should be doing.
#[derive(Clone)]
pub enum Want {
    /// `restart` starts it again even if nothing changed ("Try again").
    Run { config: OutputConfig, restart: bool },
    Off,
}

/// Outputs that could not be started, and why.
pub type Errors = Arc<Mutex<BTreeMap<OutputId, String>>>;

#[derive(Default)]
struct Wishes {
    next: BTreeMap<OutputId, Want>,
    working: bool,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    wishes: Mutex<Wishes>,
    changed: Condvar,
}

pub struct Lane {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// What cannot change while an output runs.
type Transport = (String, u32, u32, rhema_output::AlphaMode);

fn transport(c: &OutputConfig) -> Transport {
    let kind = match &c.kind {
        OutputKind::Ndi { source_name, rate } => format!("ndi {} {source_name}", rate.fps()),
        OutputKind::Paced { name, rate, .. } => format!("paced {} {name}", rate.fps()),
        OutputKind::Projector { .. } => "projector".into(),
        OutputKind::Monitor(_) => "monitor".into(),
        OutputKind::Tap => "tap".into(),
    };
    (kind, c.width, c.height, c.alpha)
}

impl Lane {
    pub fn start(name: &str, svc: Arc<OutputService>, errors: Errors, news: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<Lane> {
        let shared = Arc::new(Shared::default());
        let mine = shared.clone();
        let thread = std::thread::Builder::new().name(format!("rhema-out-{name}")).spawn(move || run(&mine, &svc, &errors, &*news))?;
        Ok(Lane { shared, thread: Some(thread) })
    }

    pub fn want(&self, id: OutputId, want: Want) {
        self.shared.wishes.lock().next.insert(id, want);
        self.shared.changed.notify_all();
    }

    /// Whether everything asked for has been done.
    pub fn is_idle(&self) -> bool {
        let w = self.shared.wishes.lock();
        w.next.is_empty() && !w.working
    }

    /// Finish what was asked and end, without waiting for it.
    pub fn retire(mut self) {
        self.finish();
        self.thread = None;
    }

    fn finish(&self) {
        self.shared.wishes.lock().stop = true;
        self.shared.changed.notify_all();
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.finish();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(shared: &Shared, svc: &OutputService, errors: &Errors, news: &(dyn Fn() + Send + Sync)) {
    let mut running: BTreeMap<OutputId, Transport> = BTreeMap::new();
    loop {
        let (id, want) = {
            let mut w = shared.wishes.lock();
            w.working = false;
            loop {
                if let Some(next) = w.next.pop_first() {
                    w.working = true;
                    break next;
                }
                if w.stop {
                    return;
                }
                shared.changed.wait(&mut w);
            }
        };
        let done = match want {
            Want::Off => {
                running.remove(&id);
                svc.stop(id);
                Ok(())
            }
            Want::Run { config, restart } => {
                let new = transport(&config);
                if !restart && running.get(&id) == Some(&new) {
                    svc.restyle(id, &config.theme, config.keyed_black, config.main)
                } else {
                    running.remove(&id);
                    let started = start(shared, svc, id, config);
                    if started.is_ok() {
                        running.insert(id, new);
                    }
                    started
                }
            }
        };
        match done {
            Ok(()) => errors.lock().remove(&id),
            Err(e) => errors.lock().insert(id, e.to_string()),
        };
        news();
    }
}

/// Start an output. When two outputs swap names, one must wait until the other lets go of it.
fn start(shared: &Shared, svc: &OutputService, id: OutputId, config: OutputConfig) -> Result<(), OutputError> {
    let mut tries = 0;
    loop {
        match svc.configure(id, config.clone()) {
            Err(e @ OutputError::DuplicateName(_)) => {
                let mut w = shared.wishes.lock();
                if tries >= 50 || w.stop || w.next.contains_key(&id) {
                    return Err(e);
                }
                tries += 1;
                shared.changed.wait_for(&mut w, Duration::from_millis(100));
            }
            done => return done.map(|_| ()),
        }
    }
}
