//! Remote control (CTL §3): the HTTP and OSC servers, on their own threads. Each command is applied
//! on the UI thread through the same `dispatch` as a key press, one at a time.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rhema_core::{Core, OperatorVia, Outcome, OutputKind, OutputState};
use rhema_remote::{
    HttpConfig, HttpServer, OscConfig, OscServer, OutputStatus, RemoteReply, RemoteRequest, StatusExtras,
    StatusFn, StatusSnapshot,
};
use rhema_ui::AppState;
use rhema_ui::data::{DataEvent, RemoteCommand, RemoteSettings, RemoteState, Secret};
use rhema_ui::outputs::Outputs;
use rune::credentials::Credentials;

use super::{Emit, keys};

/// Commands waiting for the UI thread; past this the servers answer "busy".
const BACKLOG: usize = 64;

type Status = Arc<Mutex<Arc<StatusSnapshot>>>;

enum Order {
    Set(RemoteSettings),
    /// Make a new access code and open again with it.
    NewCode,
}

/// Runs a job on the UI thread at its next turn.
pub type OnUi = Box<dyn Fn(Box<dyn FnOnce(&mut AppState) + Send>) + Send>;

pub struct Remote {
    tx: Sender<Order>,
    status: Status,
    outputs: Vec<OutputStatus>,
}

impl Remote {
    /// Starts nothing that listens: that waits for [`Remote::set`].
    pub fn start(on_ui: OnUi, emit: Emit, store: Credentials) -> std::io::Result<Self> {
        let status = Status::default();
        let (commands, queue) = mpsc::sync_channel(BACKLOG);
        std::thread::Builder::new()
            .name("remote-commands".into())
            .spawn(move || forward(&queue, &on_ui))?;
        let (tx, rx) = mpsc::channel();
        let read = status.clone();
        let read: StatusFn = Arc::new(move || read.lock().unwrap_or_else(PoisonError::into_inner).clone());
        std::thread::Builder::new()
            .name("remote".into())
            .spawn(move || manage(&rx, &commands, &read, &emit, &store))?;
        Ok(Self { tx, status, outputs: Vec::new() })
    }

    pub fn set(&self, s: RemoteSettings) {
        let _ = self.tx.send(Order::Set(s));
    }

    /// Devices using the old code stop working (CTL-30).
    pub fn new_code(&self) {
        let _ = self.tx.send(Order::NewCode);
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
                    OutputKind::Omt => "omt".into(),
                },
                state: match outputs.report(o.id).state {
                    OutputState::Off => "off",
                    OutputState::Opening => "starting",
                    OutputState::Live => "on",
                    OutputState::WaitingForDisplay => "waiting",
                    OutputState::Error(_) => "error",
                }
                .into(),
                fps: o.kind.is_feed().then_some(o.fps),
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
}

/// Hands commands to the UI thread in arrival order, the next only once the last is done, so a busy
/// desk pushes back on the servers instead of piling up work.
fn forward(queue: &Receiver<RemoteRequest>, on_ui: &OnUi) {
    while let Ok(req) = queue.recv() {
        let (done, wait) = mpsc::sync_channel::<()>(1);
        on_ui(Box::new(move |s| {
            let _done = done;
            apply(s, req);
        }));
        // An error means the job ran, or the desk is gone.
        let _ = wait.recv();
    }
}

/// Applies one command. One whose sender was already told "not applied" is dropped.
pub fn apply(s: &mut AppState, req: RemoteRequest) {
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
    // Shown in Settings (CTL-30).
    s.ui.data.received(RemoteCommand {
        at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX)),
        way: req.proto.to_string(),
        from: req.peer.ip().to_string(),
        command: req.wire.to_owned(),
        said,
    });
    if let Some(outcome) = outcome {
        req.respond(RemoteReply { outcome, live_revision: s.core.seen().live.0 });
    }
}

/// Whatever is listening now. Dropping it closes the ports.
#[derive(Default)]
struct Running {
    http: Option<HttpServer>,
    osc: Option<OscServer>,
}

fn manage(
    rx: &Receiver<Order>,
    commands: &SyncSender<RemoteRequest>,
    status: &StatusFn,
    emit: &Emit,
    store: &Credentials,
) {
    let mut running = Running::default();
    let mut settings = RemoteSettings::default();
    while let Ok(order) = rx.recv() {
        match order {
            Order::Set(s) => settings = s,
            Order::NewCode => {
                if let Err(why) = new_token(store) {
                    tracing::error!(target: "rhema::remote", "{why}");
                    emit(DataEvent::Message(format!(
                        "The access code was not replaced: {why}"
                    )));
                    continue;
                }
            }
        }
        // Close the old ports before opening new ones, which may be the same.
        let was_on = running.http.is_some() || running.osc.is_some();
        running = Running::default();
        if !settings.on() {
            if was_on {
                emit(DataEvent::RemoteState(RemoteState::Off));
            }
            continue;
        }
        let state = match open(&settings, commands, status, store) {
            Ok((now, token)) => {
                running = now;
                RemoteState::On {
                    http: running.http.as_ref().map(|h| h.local_addr().to_string()),
                    osc: running.osc.as_ref().map(|o| o.local_addr().to_string()),
                    host: settings.other_devices.then(network_address).flatten(),
                    token,
                }
            }
            Err(why) => {
                tracing::error!(target: "rhema::remote", "not started: {why}");
                RemoteState::Failed(why)
            }
        };
        emit(DataEvent::RemoteState(state));
    }
}

/// The address other devices reach this computer at: the one it would send from. Nothing is sent;
/// connecting a UDP socket only looks up the route.
fn network_address() -> Option<String> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then(|| ip.to_string())
}

fn open(
    s: &RemoteSettings,
    commands: &SyncSender<RemoteRequest>,
    status: &StatusFn,
    store: &Credentials,
) -> Result<(Running, Option<Secret>), String> {
    let bind = IpAddr::V4(if s.other_devices {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    });
    let mut now = Running::default();
    let mut code = None;
    if s.http {
        // OSC cannot carry a code, so one is only made for HTTP.
        let token = if s.other_devices {
            Some(token(store)?)
        } else {
            None
        };
        let cfg = HttpConfig {
            bind,
            port: s.http_port,
            token: token.clone(),
            ..HttpConfig::default()
        };
        let http = HttpServer::start(cfg, commands.clone(), status.clone())
            .map_err(|e| format!("port {} could not be opened ({e})", s.http_port))?;
        now.http = Some(http);
        code = token.map(Secret::new);
    }
    if s.osc {
        // OSC cannot carry a code: other devices get in only once the operator has listed them.
        let bind = if s.osc_from.is_empty() { IpAddr::V4(Ipv4Addr::LOCALHOST) } else { bind };
        let cfg = OscConfig {
            bind,
            port: s.osc_port,
            allowlist: s.osc_from.clone(),
        };
        let osc = OscServer::start(cfg, commands.clone())
            .map_err(|e| format!("port {} could not be opened ({e})", s.osc_port))?;
        now.osc = Some(osc);
    }
    Ok((now, code))
}

/// The token other devices must send: made once, kept in the credential store.
fn token(store: &Credentials) -> Result<String, String> {
    match keys::read(store, keys::REMOTE_TOKEN) {
        Ok(Some(t)) if !t.is_empty() => return Ok(t),
        Ok(_) => {}
        Err(e) => return Err(format!("the access code could not be read ({e})")),
    }
    new_token(store)
}

fn new_token(store: &Credentials) -> Result<String, String> {
    let t = rhema_remote::auth::generate_token()
        .map_err(|e| format!("no access code could be made ({e})"))?;
    keys::write(store, keys::REMOTE_TOKEN, &t)
        .map_err(|e| format!("the access code could not be stored ({e})"))?;
    Ok(t)
}
