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
//!    The body is only read after every check above has passed.
//! 6. Malformed body or unknown command → 400; bad or unexpected value → 422.
//!
//! `/api/v1/command` and `/api/v1/control` share one handler (the #146 404 fix, CTL-22).
//!
//! The server is a small HTTP/1.1 implementation on `std::net` rather than a library, because it
//! must bound every read and write in time: one request per connection, the whole request within
//! `io_timeout`, a cap on connections overall and per address. A client that stalls — before or
//! after authenticating — costs one short-lived thread and nothing else.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rhema_core::Outcome;
use serde_json::{Value, json};

use crate::auth::{constant_time_eq, presented_token, token_required};
use crate::command::{CommandError, WIRE_COMMANDS, WireValue, parse_command, spec};
use crate::{Proto, REMOTE_SOURCE, RemoteRequest, StatusFn};

/// Largest accepted request body (CTL §3).
pub const MAX_BODY: usize = 4096;
/// Largest accepted request line + headers.
const MAX_HEAD: usize = 8192;
/// How long a refused request's unread bytes are drained before closing, so the client reads our
/// answer instead of a TCP reset.
const LINGER: Duration = Duration::from_millis(250);
/// Most bytes drained while lingering.
const LINGER_BYTES: usize = 64 * 1024;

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
    /// How long a client gets to send its whole request (headers and body). A connection that is
    /// slower is closed, so stalled clients cannot hold the server.
    pub io_timeout: Duration,
    /// Most connections served at once; further ones are closed immediately.
    pub max_connections: usize,
    /// Most connections served at once from one address, so one device cannot use them all.
    pub max_connections_per_peer: usize,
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
            io_timeout: Duration::from_secs(5),
            max_connections: 64,
            max_connections_per_peer: 16,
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
    conns: Mutex<HashMap<IpAddr, usize>>,
}

/// One admitted connection; dropping it frees its slot.
struct Slot {
    ctx: Arc<Ctx>,
    ip: IpAddr,
}

impl Slot {
    fn admit(ctx: &Arc<Ctx>, ip: IpAddr) -> Option<Self> {
        let mut conns = ctx.conns.lock().unwrap_or_else(PoisonError::into_inner);
        let total: usize = conns.values().sum();
        let mine = conns.get(&ip).copied().unwrap_or(0);
        if total >= ctx.cfg.max_connections.max(1)
            || mine >= ctx.cfg.max_connections_per_peer.max(1)
        {
            return None;
        }
        conns.insert(ip, mine + 1);
        Some(Self {
            ctx: ctx.clone(),
            ip,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut conns = self
            .ctx
            .conns
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = conns.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                conns.remove(&self.ip);
            }
        }
    }
}

/// A running HTTP server. Dropping it stops it.
pub struct HttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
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
        let bind_err = |e: io::Error| StartError::Bind {
            addr: want,
            reason: e.to_string(),
        };
        let listener = TcpListener::bind(want).map_err(bind_err)?;
        let addr = listener.local_addr().map_err(bind_err)?;
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = Arc::new(Ctx {
            require_token: token_required(cfg.bind, token),
            cfg,
            tx,
            status,
            conns: Mutex::new(HashMap::new()),
        });
        let flag = stop.clone();
        let accept = std::thread::Builder::new()
            .name("remote-http".into())
            .spawn(move || accept_loop(&listener, &ctx, &flag))
            .map_err(bind_err)?;
        tracing::info!(target: "rhema::remote", "HTTP remote listening on {addr}");
        Ok(Self {
            addr,
            stop,
            accept: Some(accept),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops accepting and closes the socket. Requests already being served finish on their own
    /// (each is bounded by `io_timeout` + `reply_timeout`); stopping never waits on a client.
    pub fn stop(&mut self) {
        let Some(accept) = self.accept.take() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        // The accept thread is blocked in `accept`; a connection to ourselves wakes it.
        let ip = match self.addr.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        let wake = SocketAddr::new(ip, self.addr.port());
        if TcpStream::connect_timeout(&wake, Duration::from_secs(1)).is_ok() {
            let _ = accept.join();
        }
        // Otherwise the thread exits (and closes the socket) at the next connection attempt.
        tracing::info!(target: "rhema::remote", "HTTP remote stopped");
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: &TcpListener, ctx: &Arc<Ctx>, stop: &AtomicBool) {
    loop {
        let conn = listener.accept();
        if stop.load(Ordering::Acquire) {
            return;
        }
        let (stream, peer) = match conn {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!(target: "rhema::remote", "http accept error: {e}");
                // Out of descriptors or similar: do not spin.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        let Some(slot) = Slot::admit(ctx, peer.ip()) else {
            tracing::debug!(target: "rhema::remote", "http connection limit reached, closed {peer}");
            continue;
        };
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("remote-http-conn".into())
            .spawn(move || {
                let _slot = slot;
                serve(&ctx, stream, peer);
            });
        if let Err(e) = spawned {
            tracing::debug!(target: "rhema::remote", "http could not serve {peer}: {e}");
        }
    }
}

/// What we answer with.
struct Reply {
    code: u16,
    body: Value,
    allow: Option<&'static str>,
}

fn json_response(code: u16, body: &Value) -> Reply {
    Reply {
        code,
        body: body.clone(),
        allow: None,
    }
}

fn fail(code: u16, reason: &str) -> Reply {
    json_response(code, &json!({ "success": false, "reason": reason }))
}

fn reason_phrase(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// A parsed request line and headers. The target is never logged: it can carry `?token=`.
struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

enum HeadError {
    /// The client went away or was too slow; nothing to answer.
    Gone,
    TooLarge,
    Malformed,
}

/// The connection plus any body bytes that arrived with the headers.
struct Conn {
    stream: TcpStream,
    leftover: Vec<u8>,
    deadline: Instant,
}

impl Conn {
    /// One `read`, bounded by the request deadline.
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self
            .deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(io::ErrorKind::TimedOut)?;
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }

    fn read_head(&mut self) -> Result<Head, HeadError> {
        let mut buf: Vec<u8> = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];
        let end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if buf.len() > MAX_HEAD {
                return Err(HeadError::TooLarge);
            }
            match self.read_some(&mut chunk) {
                Ok(0) | Err(_) => return Err(HeadError::Gone),
                Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
            }
        };
        self.leftover = buf.get(end + 4..).unwrap_or_default().to_vec();
        let text = buf
            .get(..end)
            .and_then(|b| std::str::from_utf8(b).ok())
            .ok_or(HeadError::Malformed)?;
        let mut lines = text.split("\r\n");
        let mut parts = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some(version), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(HeadError::Malformed);
        };
        if method.is_empty() || target.is_empty() || !version.starts_with("HTTP/1.") {
            return Err(HeadError::Malformed);
        }
        let mut headers = Vec::new();
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(HeadError::Malformed)?;
            if name.is_empty() || name.bytes().any(|c| c.is_ascii_whitespace()) {
                return Err(HeadError::Malformed);
            }
            headers.push((name.to_owned(), value.trim().to_owned()));
        }
        Ok(Head {
            method: method.to_owned(),
            target: target.to_owned(),
            headers,
        })
    }

    /// Reads exactly `len` body bytes (`len` ≤ [`MAX_BODY`]).
    fn read_body(&mut self, len: usize) -> io::Result<Vec<u8>> {
        let mut body = std::mem::take(&mut self.leftover);
        body.truncate(len);
        let mut chunk = [0u8; 1024];
        while body.len() < len {
            let want = (len - body.len()).min(chunk.len());
            let n = self.read_some(chunk.get_mut(..want).unwrap_or_default())?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            body.extend_from_slice(chunk.get(..n).unwrap_or_default());
        }
        Ok(body)
    }

    fn respond(mut self, reply: &Reply) {
        let body = reply.body.to_string();
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            reply.code,
            reason_phrase(reply.code),
            body.len()
        );
        if let Some(allow) = reply.allow {
            out.push_str("Allow: ");
            out.push_str(allow);
            out.push_str("\r\n");
        }
        out.push_str("\r\n");
        out.push_str(&body);
        if let Err(e) = self.stream.write_all(out.as_bytes()) {
            tracing::debug!(target: "rhema::remote", "http respond failed: {e}");
            return;
        }
        // Closing with unread request bytes resets the connection and can lose the answer, so
        // half-close and drain briefly (bounded in time and size) before dropping the socket.
        let _ = self.stream.shutdown(Shutdown::Write);
        self.deadline = Instant::now() + LINGER;
        let mut chunk = [0u8; 1024];
        let mut drained = 0;
        while drained < LINGER_BYTES {
            match self.read_some(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => drained += n,
            }
        }
    }
}

fn serve(ctx: &Ctx, stream: TcpStream, peer: SocketAddr) {
    if stream
        .set_write_timeout(Some(ctx.cfg.io_timeout.max(Duration::from_millis(1))))
        .is_err()
    {
        return;
    }
    let mut conn = Conn {
        stream,
        leftover: Vec::new(),
        deadline: Instant::now() + ctx.cfg.io_timeout,
    };
    let reply = match conn.read_head() {
        Ok(head) => route(ctx, &head, &mut conn, peer),
        Err(HeadError::Gone) => return,
        Err(HeadError::TooLarge) => fail(431, "request headers too large"),
        Err(HeadError::Malformed) => fail(400, "malformed request"),
    };
    conn.respond(&reply);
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

fn route(ctx: &Ctx, head: &Head, conn: &mut Conn, peer: SocketAddr) -> Reply {
    if ctx.cfg.bind.is_loopback() {
        let mut hosts = head.all("host");
        let ok = hosts.next().is_some_and(is_loopback_host) && hosts.next().is_none();
        if !ok {
            return fail(403, "forbidden host");
        }
    }
    let (path, query) = head
        .target
        .split_once('?')
        .map_or((head.target.as_str(), None), |(p, q)| (p, Some(q)));
    let allowed = match path {
        "/api/v1/health" | "/api/v1/status" | "/api/v1/actions" => "GET",
        "/api/v1/command" | "/api/v1/control" => "POST",
        _ => return fail(404, "not found"),
    };
    if head.method != allowed {
        let mut r = fail(405, "method not allowed");
        r.allow = Some(allowed);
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
        let headers = head.headers.iter().map(|(n, v)| (n.as_str(), v.as_str()));
        let ok = presented_token(headers, query).is_some_and(|t| {
            !expected.is_empty() && constant_time_eq(t.as_bytes(), expected.as_bytes())
        });
        if !ok {
            return fail(401, "token missing or wrong");
        }
    }
    match path {
        "/api/v1/status" => {
            let snap = (ctx.status)();
            match serde_json::to_value(&*snap) {
                Ok(v) => json_response(200, &v),
                Err(_) => fail(500, "status unavailable"),
            }
        }
        "/api/v1/actions" => {
            let list: Vec<Value> = WIRE_COMMANDS
                .iter()
                .map(|s| json!({ "command": s.name, "value": s.value.name(), "action": s.action, "description": s.description }))
                .collect();
            json_response(200, &json!({ "actions": list }))
        }
        _ => command(ctx, head, conn, peer),
    }
}

/// Reads the body of a command request, or says why not.
fn body(head: &Head, conn: &mut Conn) -> Result<Vec<u8>, Reply> {
    if head.header("transfer-encoding").is_some() {
        return Err(fail(411, "send the body with Content-Length"));
    }
    let mut lengths = head.all("content-length");
    let len = match (lengths.next(), lengths.next()) {
        (None, _) => 0,
        (Some(v), None) if !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()) => {
            // Too many digits to fit is certainly too large.
            v.parse::<usize>().unwrap_or(usize::MAX)
        }
        _ => return Err(fail(400, "bad Content-Length")),
    };
    if len > MAX_BODY {
        return Err(fail(413, "body too large"));
    }
    if head
        .header("expect")
        .is_some_and(|e| e.eq_ignore_ascii_case("100-continue"))
        && conn.leftover.len() < len
    {
        let _ = conn.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    conn.read_body(len).map_err(|e| {
        if matches!(
            e.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ) {
            fail(408, "request body not received in time")
        } else {
            fail(400, "could not read body")
        }
    })
}

/// `POST /api/v1/command` and `POST /api/v1/control` (same handler, CTL-22).
fn command(ctx: &Ctx, head: &Head, conn: &mut Conn, peer: SocketAddr) -> Reply {
    if head.header("origin").is_some() {
        return fail(403, "browser requests are not accepted");
    }
    let is_json = head.header("content-type").is_some_and(|ct| {
        ct.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/json")
    });
    if !is_json {
        return fail(415, "Content-Type must be application/json");
    }
    let body = match body(head, conn) {
        Ok(b) => b,
        Err(reply) => return reply,
    };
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
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    let abandoned = Arc::new(AtomicBool::new(false));
    let req = RemoteRequest {
        action,
        source: REMOTE_SOURCE,
        wire,
        proto: Proto::Http,
        peer,
        reply: Some(reply_tx),
        abandoned: abandoned.clone(),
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
        Err(RecvTimeoutError::Timeout) => {
            // We are about to tell the client it was not applied; the app must not apply it
            // later when it catches up (the client will have retried or moved on).
            abandoned.store(true, Ordering::Release);
            fail(503, "not applied in time")
        }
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
