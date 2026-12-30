//! Remote control (CTL §3): the HTTP and OSC servers, on their own threads. Each command is applied
//! on the UI thread through the same `dispatch` as a key press, one at a time.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rhema_core::{Core, OperatorVia, Outcome, OutputKind, OutputState};
use rhema_remote::{
    CommandLog, CommandLogEntry, HttpConfig, HttpServer, OscConfig, OscServer, OutputStatus, RemoteReply, RemoteRequest,
    StatusExtras, StatusFn, StatusSnapshot,
};
use rhema_ui::AppState;
use rhema_ui::data::{DataEvent, RemoteSettings, RemoteState};
use rhema_ui::outputs::Outputs;
use rune::credentials::Credentials;

use super::{Emit, keys};

/// Commands waiting for the UI thread; past this the servers answer "busy".
const BACKLOG: usize = 64;

type Status = Arc<Mutex<Arc<StatusSnapshot>>>;
type Log = Arc<Mutex<CommandLog>>;
/// Runs a job on the UI thread at its next turn.
pub type OnUi = Box<dyn Fn(Box<dyn FnOnce(&mut AppState) + Send>) + Send>;

pub struct Remote {
    tx: Sender<RemoteSettings>,
    status: Status,
    log: Log,
    outputs: Vec<OutputStatus>,
}

impl Remote {
    /// Starts nothing that listens: that waits for [`Remote::set`].
    pub fn start(on_ui: OnUi, emit: Emit, store: Credentials) -> std::io::Result<Self> {
        let status = Status::default();
        let log = Log::default();
        let (commands, queue) = mpsc::sync_channel(BACKLOG);
        let for_queue = log.clone();
        std::thread::Builder::new()
            .name("remote-commands".into())
            .spawn(move || forward(&queue, &on_ui, &for_queue))?;
        let (tx, rx) = mpsc::channel();
        let read = status.clone();
        let read: StatusFn = Arc::new(move || read.lock().unwrap_or_else(PoisonError::into_inner).clone());
        std::thread::Builder::new()
            .name("remote".into())
            .spawn(move || manage(&rx, &commands, &read, &emit, &store))?;
        Ok(Self { tx, status, log, outputs: Vec::new() })
    }

    pub fn set(&self, s: RemoteSettings) {
        let _ = self.tx.send(s);
    }

    /// Called after every input, so `/status` is never behind `Core` (CTL-23).
    pub fn publish(&self, core: &Core) {
        let extras = StatusExtras { outputs: self.outputs.clone(), version: env!("CARGO_PKG_VERSION").into() };
        let next = Arc::new(StatusSnapshot::from_core(core, &extras));
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = next;
    }

    /// The outputs or what they are doing changed.
    pub fn outputs(&mut self, core: &Core, outputs: &Outputs) {
        let list: Vec<OutputStatus> = outputs
            .settings
            .outputs
            .iter()
            .map(|o| OutputStatus {
                id: o.name.clone(),
                kind: match o.kind {
                    OutputKind::Display => "display".into(),
                    OutputKind::Ndi => "ndi".into(),
                },
                state: match outputs.report(o.id).state {
                    OutputState::Off => "off",
                    OutputState::Opening => "starting",
                    OutputState::Live => "on",
                    OutputState::WaitingForDisplay => "waiting",
                    OutputState::Error(_) => "error",
                }
                .into(),
                fps: (o.kind == OutputKind::Ndi).then_some(o.fps),
            })
            .collect();
        if list != self.outputs {
            self.outputs = list;
            self.publish(core);
        }
    }

    pub fn status(&self) -> Arc<StatusSnapshot> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The last commands received, newest first (CTL-30), for Settings.
    #[allow(dead_code, reason = "the Settings screen shows this")]
    pub fn commands(&self) -> Vec<CommandLogEntry> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).entries().cloned().collect()
    }
}

/// Hands commands to the UI thread in arrival order, the next only once the last is done, so a busy
/// desk pushes back on the servers instead of piling up work.
fn forward(queue: &Receiver<RemoteRequest>, on_ui: &OnUi, log: &Log) {
    while let Ok(req) = queue.recv() {
        let (done, wait) = mpsc::sync_channel::<()>(1);
        let log = log.clone();
        on_ui(Box::new(move |s| {
            let _done = done;
            apply(s, req, &log);
        }));
        // An error means the job ran, or the desk is gone.
        let _ = wait.recv();
    }
}

/// Applies one command. One whose sender was already told "not applied" is dropped.
pub fn apply(s: &mut AppState, req: RemoteRequest, log: &Mutex<CommandLog>) {
    let outcome = if req.is_abandoned() {
        None
    } else {
        Some(rhema_ui::dispatch(s, req.action.clone(), OperatorVia::Remote))
    };
    let said = match &outcome {
        None => "too late, not applied".to_owned(),
        Some(Outcome::Applied) => "applied".to_owned(),
        Some(Outcome::NoOp(why)) => (*why).to_owned(),
        Some(Outcome::Rejected(why)) => why.clone(),
        Some(Outcome::NeedsConfirm(why)) => format!("waiting for the operator: {why}"),
    };
    tracing::info!(target: "rhema::remote", "{} {} from {}: {said}", req.proto, req.wire, req.peer);
    log.lock().unwrap_or_else(PoisonError::into_inner).push(CommandLogEntry {
        at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX)),
        proto: req.proto,
        peer: req.peer,
        wire: req.wire,
        outcome: said,
    });
    if let Some(outcome) = outcome {
        req.respond(RemoteReply { outcome, live_revision: s.core.live.rev.0 });
    }
}

fn manage(
    rx: &Receiver<RemoteSettings>,
    commands: &SyncSender<RemoteRequest>,
    status: &StatusFn,
    emit: &Emit,
    store: &Credentials,
) {
    let mut running: Option<(HttpServer, OscServer)> = None;
    while let Ok(s) = rx.recv() {
        // Close the old ports before opening new ones, which may be the same.
        let was_on = running.take().is_some();
        if !s.on {
            if was_on {
                emit(DataEvent::RemoteState(RemoteState::Off));
            }
            continue;
        }
        let state = match open(&s, commands, status, store) {
            Ok((http, osc, token)) => {
                let on = RemoteState::On {
                    http: http.local_addr().to_string(),
                    osc: osc.local_addr().to_string(),
                    token,
                };
                running = Some((http, osc));
                on
            }
            Err(why) => {
                tracing::error!(target: "rhema::remote", "not started: {why}");
                RemoteState::Failed(why)
            }
        };
        emit(DataEvent::RemoteState(state));
    }
}

fn open(
    s: &RemoteSettings,
    commands: &SyncSender<RemoteRequest>,
    status: &StatusFn,
    store: &Credentials,
) -> Result<(HttpServer, OscServer, Option<String>), String> {
    let (bind, token) = if s.other_devices {
        (Ipv4Addr::UNSPECIFIED, Some(token(store)?))
    } else {
        (Ipv4Addr::LOCALHOST, None)
    };
    let bind = IpAddr::V4(bind);
    let cfg = HttpConfig { bind, port: s.http_port, token: token.clone(), ..HttpConfig::default() };
    let http = HttpServer::start(cfg, commands.clone(), status.clone())
        .map_err(|e| format!("port {} could not be opened ({e})", s.http_port))?;
    let osc = OscConfig { bind, port: s.osc_port, allowlist: s.osc_from.clone() };
    let osc = OscServer::start(osc, commands.clone())
        .map_err(|e| format!("port {} could not be opened ({e})", s.osc_port))?;
    Ok((http, osc, token))
}

/// The token other devices must send: made once, kept in the credential store.
fn token(store: &Credentials) -> Result<String, String> {
    match keys::read(store, keys::REMOTE_TOKEN) {
        Ok(Some(t)) if !t.is_empty() => return Ok(t),
        Ok(_) => {}
        Err(e) => return Err(format!("the access code could not be read ({e})")),
    }
    let t = rhema_remote::auth::generate_token().map_err(|e| format!("no access code could be made ({e})"))?;
    keys::write(store, keys::REMOTE_TOKEN, &t).map_err(|e| format!("the access code could not be stored ({e})"))?;
    Ok(t)
}
