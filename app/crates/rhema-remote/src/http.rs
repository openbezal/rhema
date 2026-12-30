//! HTTP remote API (CTL §3 "HTTP endpoints").
//!
//! Security rules, in the order they are checked:
//! 1. Loopback binds only answer requests whose `Host` names loopback (blocks DNS rebinding,
//!    which would otherwise make a web page same-origin with us) → 403.
//! 2. Unknown path → 404; known path, wrong method → 405. No CORS headers are ever sent, and
//!    `OPTIONS` preflights get 405, so a browser never gets permission to call us.
//! 3. Token (when required: always on a LAN bind, on loopback only if one is set) → 401.
//!    `/api/v1/health` is open.
//! 4. `POST` carrying an `Origin` header came from a browser → 403.
//! 5. `POST` must be `Content-Type: application/json` → 415, body ≤ 4 KiB → 413.
//! 6. Malformed body or unknown command → 400; bad or unexpected value → 422.
//!
//! `/api/v1/command` and `/api/v1/control` share one handler (the #146 404 fix, CTL-22).

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::Duration;

use rhema_core::Outcome;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::auth::{constant_time_eq, presented_token, token_required};
use crate::command::{CommandError, WIRE_COMMANDS, WireValue, parse_command, spec};
use crate::{Proto, REMOTE_SOURCE, RemoteRequest, StatusFn};

/// Largest accepted request body (CTL §3).
pub const MAX_BODY: usize = 4096;

#[derive(Clone, Debug)]
pub struct HttpConfig {
    /// `127.0.0.1` by default; `0.0.0.0` when "Allow control from other devices" is on.
    pub bind: IpAddr,
    /// `8080` by default; `0` picks a free port (tests).
    pub port: u16,
    /// Required on a non-loopback bind; optional on loopback.
    pub token: Option<String>,
    /// How long to wait for `Core` to apply a command before answering 503.
    pub reply_timeout: Duration,
    pub workers: usize,
    /// Reported by `/api/v1/health`.
    pub version: String,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 8080,
            token: None,
            reply_timeout: Duration::from_secs(2),
            workers: 4,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("a token is required to allow control from other devices")]
    TokenRequired,
    #[error("could not listen on {addr}: {reason}")]
    Bind { addr: SocketAddr, reason: String },
}

struct Ctx {
    cfg: HttpConfig,
    require_token: bool,
    tx: SyncSender<RemoteRequest>,
    status: StatusFn,
}

/// A running HTTP server. Dropping it stops it.
pub struct HttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    server: Option<Arc<Server>>,
}

impl HttpServer {
    /// Binds and starts serving. Fails before binding if a LAN bind has no token.
    pub fn start(
        cfg: HttpConfig,
        tx: SyncSender<RemoteRequest>,
        status: StatusFn,
    ) -> Result<Self, StartError> {
        let token = cfg.token.as_deref().filter(|t| !t.is_empty());
        if !cfg.bind.is_loopback() && token.is_none() {
            return Err(StartError::TokenRequired);
        }
        let want = SocketAddr::new(cfg.bind, cfg.port);
        let server = Server::http(want).map_err(|e| StartError::Bind {
            addr: want,
            reason: e.to_string(),
        })?;
        let addr = server.server_addr().to_ip().unwrap_or(want);
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = Arc::new(Ctx {
            require_token: token_required(cfg.bind, token),
            cfg,
            tx,
            status,
        });
        let workers = (0..ctx.cfg.workers.max(1))
            .filter_map(|i| {
                let (server, stop, ctx) = (server.clone(), stop.clone(), ctx.clone());
                std::thread::Builder::new()
                    .name(format!("remote-http-{i}"))
                    .spawn(move || {
                        while !stop.load(Ordering::Acquire) {
                            match server.recv_timeout(Duration::from_millis(100)) {
                                Ok(Some(rq)) => handle(&ctx, rq),
                                Ok(None) => {}
                                Err(e) => tracing::debug!(target: "rhema::remote", "http accept error: {e}"),
                            }
                        }
                    })
                    .ok()
            })
            .collect();
        tracing::info!(target: "rhema::remote", "HTTP remote listening on {addr}");
        Ok(Self {
            addr,
            stop,
            workers,
            server: Some(server),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops accepting, waits for in-flight requests, and closes the socket.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
        if self.server.take().is_some() {
            tracing::info!(target: "rhema::remote", "HTTP remote stopped");
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn json_response(code: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let mut r = Response::from_data(body.to_string().into_bytes()).with_status_code(code);
    if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]) {
        r.add_header(h);
    }
    r
}

fn fail(code: u16, reason: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    json_response(code, &json!({ "success": false, "reason": reason }))
}

fn header<'a>(rq: &'a Request, name: &str) -> Option<&'a str> {
    rq.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

/// Whether a `Host` header value names a loopback host.
fn is_loopback_host(host: &str) -> bool {
    let h = host.trim();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        h.rsplit_once(':').map_or(h, |(n, port)| {
            if port.bytes().all(|c| c.is_ascii_digit()) {
                n
            } else {
                h
            }
        })
    };
    name.eq_ignore_ascii_case("localhost")
        || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn handle(ctx: &Ctx, mut rq: Request) {
    let resp = route(ctx, &mut rq);
    if let Err(e) = rq.respond(resp) {
        tracing::debug!(target: "rhema::remote", "http respond failed: {e}");
    }
}

fn route(ctx: &Ctx, rq: &mut Request) -> Response<std::io::Cursor<Vec<u8>>> {
    if ctx.cfg.bind.is_loopback() && !header(rq, "host").is_some_and(is_loopback_host) {
        return fail(403, "forbidden host");
    }
    let url = rq.url().to_owned();
    let (path, query) = url
        .split_once('?')
        .map_or((url.as_str(), None), |(p, q)| (p, Some(q)));
    let method = rq.method().clone();
    let allowed = match path {
        "/api/v1/health" | "/api/v1/status" | "/api/v1/actions" => "GET",
        "/api/v1/command" | "/api/v1/control" => "POST",
        _ => return fail(404, "not found"),
    };
    if method.as_str() != allowed {
        let mut r = fail(405, "method not allowed");
        if let Ok(h) = Header::from_bytes(&b"Allow"[..], allowed.as_bytes()) {
            r.add_header(h);
        }
        return r;
    }
    if path == "/api/v1/health" {
        return json_response(
            200,
            &json!({ "status": "ok", "service": "rhema", "version": ctx.cfg.version }),
        );
    }
    if ctx.require_token {
        let expected = ctx.cfg.token.as_deref().unwrap_or_default();
        let headers = rq
            .headers()
            .iter()
            .map(|h| (h.field.as_str().as_str(), h.value.as_str()));
        let ok = presented_token(headers, query).is_some_and(|t| {
            !expected.is_empty() && constant_time_eq(t.as_bytes(), expected.as_bytes())
        });
        if !ok {
            return fail(401, "token missing or wrong");
        }
    }
    match (method, path) {
        (Method::Get, "/api/v1/status") => {
            let snap = (ctx.status)();
            match serde_json::to_value(&*snap) {
                Ok(v) => json_response(200, &v),
                Err(_) => fail(500, "status unavailable"),
            }
        }
        (Method::Get, _) => {
            let list: Vec<Value> = WIRE_COMMANDS
                .iter()
                .map(|s| json!({ "command": s.name, "value": s.value.name(), "action": s.action, "description": s.description }))
                .collect();
            json_response(200, &json!({ "actions": list }))
        }
        _ => command(ctx, rq),
    }
}

/// `POST /api/v1/command` and `POST /api/v1/control` (same handler, CTL-22).
fn command(ctx: &Ctx, rq: &mut Request) -> Response<std::io::Cursor<Vec<u8>>> {
    if header(rq, "origin").is_some() {
        return fail(403, "browser requests are not accepted");
    }
    let is_json = header(rq, "content-type").is_some_and(|ct| {
        ct.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/json")
    });
    if !is_json {
        return fail(415, "Content-Type must be application/json");
    }
    if rq.body_length().is_some_and(|n| n > MAX_BODY) {
        return fail(413, "body too large");
    }
    let mut body = Vec::with_capacity(256);
    if rq
        .as_reader()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut body)
        .is_err()
    {
        return fail(400, "could not read body");
    }
    if body.len() > MAX_BODY {
        return fail(413, "body too large");
    }
    let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&body) else {
        return fail(400, "body must be a JSON object");
    };
    let Some(Value::String(name)) = obj.get("command") else {
        return fail(400, "missing \"command\"");
    };
    let value = match obj.get("value") {
        None | Some(Value::Null) => WireValue::None,
        Some(Value::Bool(b)) => WireValue::Bool(*b),
        Some(Value::Number(n)) => n.as_i64().map_or_else(
            || WireValue::Float(n.as_f64().unwrap_or(f64::NAN)),
            WireValue::Int,
        ),
        Some(Value::String(s)) => WireValue::Str(s.clone()),
        Some(Value::Array(_)) => WireValue::Unsupported("array".into()),
        Some(Value::Object(_)) => WireValue::Unsupported("object".into()),
    };
    let action = match parse_command(name, value) {
        Ok(a) => a,
        Err(e @ CommandError::Unknown(_)) => return fail(400, &e.to_string()),
        Err(e) => return fail(422, &e.to_string()),
    };
    let wire = spec(name).map_or("?", |s| s.name);
    let peer = rq
        .remote_addr()
        .copied()
        .unwrap_or_else(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0));
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    let req = RemoteRequest {
        action,
        source: REMOTE_SOURCE,
        wire,
        proto: Proto::Http,
        peer,
        reply: Some(reply_tx),
    };
    match ctx.tx.try_send(req) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            tracing::warn!(target: "rhema::remote", "remote queue full, dropped {wire} from {peer}");
            return fail(503, "busy");
        }
        Err(TrySendError::Disconnected(_)) => return fail(503, "app is not accepting commands"),
    }
    match reply_rx.recv_timeout(ctx.cfg.reply_timeout) {
        Ok(reply) => {
            let rev = reply.live_revision;
            match reply.outcome {
                Outcome::Applied => json_response(
                    200,
                    &json!({ "success": true, "outcome": "applied", "live_revision": rev }),
                ),
                Outcome::NoOp(reason) => json_response(
                    200,
                    &json!({ "success": true, "outcome": "noop", "reason": reason, "live_revision": rev }),
                ),
                Outcome::Rejected(reason) => json_response(
                    409,
                    &json!({ "success": false, "outcome": "rejected", "reason": reason, "live_revision": rev }),
                ),
                Outcome::NeedsConfirm(q) => json_response(
                    409,
                    &json!({ "success": false, "outcome": "needs_confirm", "reason": q, "live_revision": rev }),
                ),
            }
        }
        Err(RecvTimeoutError::Timeout) => fail(503, "not applied within 2 s"),
        Err(RecvTimeoutError::Disconnected) => fail(503, "app dropped the command"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_names() {
        for h in [
            "127.0.0.1",
            "127.0.0.1:8080",
            "localhost:8080",
            "LOCALHOST",
            "[::1]:8080",
            "[::1]",
            "127.0.0.2:1",
        ] {
            assert!(is_loopback_host(h), "{h}");
        }
        for h in [
            "evil.example",
            "evil.example:8080",
            "192.168.1.4:8080",
            "localhost.evil.example",
            "",
            "[fe80::1]:80",
        ] {
            assert!(!is_loopback_host(h), "{h}");
        }
    }
}
