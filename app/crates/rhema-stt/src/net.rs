//! Real WebSocket transport: TCP (direct or via HTTP CONNECT proxy) → TLS validated by the OS
//! trust store (STT-32) → WebSocket handshake with `Authorization: Token …` (STT-20).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, Uri, header};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::BoxFuture;
use crate::event::SttFailure;
use crate::message::handshake_reason;
use crate::proxy::{
    MAX_CONNECT_RESPONSE, ProxyConfig, ProxyTarget, check_connect_response, system_proxy_from_env,
};
use crate::transport::{
    ConnectRequest, Connection, Incoming, Outgoing, Socket, SocketError, Transport,
};

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
type Stream = Box<dyn Io>;

/// How long the direct attempt may take before the system proxy is tried.
const DIRECT_BEFORE_PROXY: std::time::Duration = std::time::Duration::from_secs(3);

/// tokio-tungstenite over rustls with the platform certificate verifier.
#[derive(Debug, Default, Clone, Copy)]
pub struct WsTransport;

impl Transport for WsTransport {
    fn connect(&self, req: ConnectRequest) -> BoxFuture<'_, Result<Connection, SttFailure>> {
        Box::pin(connect(req))
    }

    fn prepare(&self, url: &str) -> BoxFuture<'_, ()> {
        let t = target(url);
        Box::pin(async move {
            let Ok(t) = t else { return };
            for wait in [0, 1, 5, 20] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                if look_up(&t.host, t.port).await.is_ok() {
                    return;
                }
            }
        })
    }
}

struct Target {
    host: String,
    port: u16,
    tls: bool,
}

fn target(url: &str) -> Result<Target, SttFailure> {
    let uri: Uri = url
        .parse()
        .map_err(|e| SttFailure::Internal(format!("bad endpoint: {e}")))?;
    let tls = match uri.scheme_str() {
        Some("wss") => true,
        Some("ws") => false,
        other => {
            return Err(SttFailure::Internal(format!(
                "bad endpoint scheme {other:?}"
            )));
        }
    };
    let host = uri
        .host()
        .ok_or_else(|| SttFailure::Internal("endpoint has no host".into()))?
        .to_owned();
    let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });
    Ok(Target { host, port, tls })
}

async fn connect(req: ConnectRequest) -> Result<Connection, SttFailure> {
    let t = target(&req.url)?;
    let (tcp, via_proxy) = match &req.proxy {
        ProxyConfig::None => (direct(&t.host, t.port).await?, false),
        ProxyConfig::Manual(p) => (tunnel(p, &t.host, t.port).await?, false),
        ProxyConfig::System => {
            let proxy = system_proxy_from_env(|k| std::env::var(k).ok(), &t.host);
            // With a proxy to fall back to, a firewall that silently drops traffic must not eat
            // the whole 10 s connect budget before the proxy is tried (STT-31).
            let attempt = match &proxy {
                Some(_) => tokio::time::timeout(DIRECT_BEFORE_PROXY, direct(&t.host, t.port))
                    .await
                    .unwrap_or(Err(SttFailure::ConnectTimeout)),
                None => direct(&t.host, t.port).await,
            };
            match (attempt, proxy) {
                (Ok(s), _) => (s, false),
                (Err(e), Some(p)) if e.is_network() => {
                    tracing::info!(target: "stt", "direct connection failed ({e}); trying system proxy {p:?}");
                    (tunnel(&p, &t.host, t.port).await?, true)
                }
                (Err(e), _) => return Err(e),
            }
        }
    };
    let stream: Stream = if t.tls {
        Box::new(tls(tcp, &t.host).await?)
    } else {
        Box::new(tcp)
    };
    let ws = handshake(&req, stream).await?;
    Ok(Connection {
        socket: Box::new(WsSocket { ws }),
        via_proxy,
    })
}

/// Where each host was last found. Some routers leave a lookup unanswered for ten seconds or more,
/// and the system forgets an address within a minute; the address itself still works then. Who
/// answers there is checked by TLS as always.
static FOUND: LazyLock<Mutex<HashMap<String, Vec<SocketAddr>>>> = LazyLock::new(Mutex::default);

/// A lookup slower than this gives way to the address found before.
const SLOW_LOOKUP: Duration = Duration::from_millis(500);
/// How long an address found before has to answer.
const FOUND_ANSWERS: Duration = Duration::from_secs(3);

async fn look_up(host: &str, port: u16) -> Result<Vec<SocketAddr>, SttFailure> {
    let name = host.to_owned();
    // A task of its own: when the connection cannot wait for it, its answer still serves the next.
    let task = tokio::spawn(async move {
        let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), port)).await.map_err(|_| SttFailure::DnsFailed)?.collect();
        if found.is_empty() {
            return Err(SttFailure::DnsFailed);
        }
        FOUND.lock().unwrap_or_else(PoisonError::into_inner).insert(name, found.clone());
        Ok(found)
    });
    task.await.unwrap_or(Err(SttFailure::DnsFailed))
}

async fn direct(host: &str, port: u16) -> Result<TcpStream, SttFailure> {
    let found = FOUND.lock().unwrap_or_else(PoisonError::into_inner).get(host).cloned().unwrap_or_default();
    let tcp = reach(found.into_iter().map(|a| SocketAddr::new(a.ip(), port)).collect(), look_up(host, port)).await?;
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}

/// Connects to what `lookup` finds, or to `found` when that is slow or fails.
async fn reach(found: Vec<SocketAddr>, lookup: impl Future<Output = Result<Vec<SocketAddr>, SttFailure>>) -> Result<TcpStream, SttFailure> {
    tokio::pin!(lookup);
    let mut answer = None;
    if !found.is_empty() {
        answer = tokio::time::timeout(SLOW_LOOKUP, &mut lookup).await.ok();
        if !matches!(answer, Some(Ok(_))) {
            tracing::info!(target: "stt", "the address lookup is slow or failed; using the address found before");
            if let Ok(Ok(tcp)) = tokio::time::timeout(FOUND_ANSWERS, TcpStream::connect(&found[..])).await {
                return Ok(tcp);
            }
        }
    }
    let addrs = match answer {
        Some(a) => a,
        None => lookup.await,
    }?;
    TcpStream::connect(&addrs[..]).await.map_err(|e| SttFailure::Network(e.to_string()))
}

/// HTTP CONNECT tunnel to `host:port` through `proxy`.
async fn tunnel(proxy: &ProxyTarget, host: &str, port: u16) -> Result<TcpStream, SttFailure> {
    let fail =
        |what: &str, e: &dyn std::fmt::Display| SttFailure::ProxyFailed(format!("{what}: {e}"));
    let mut tcp = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|e| fail("could not reach proxy", &e))?;
    let _ = tcp.set_nodelay(true);
    tcp.write_all(proxy.connect_request(host, port).as_bytes())
        .await
        .map_err(|e| fail("write", &e))?;
    // Read byte-wise up to the blank line so no tunnelled TLS bytes are consumed.
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let n = tcp.read(&mut byte).await.map_err(|e| fail("read", &e))?;
        if n == 0 {
            return Err(SttFailure::ProxyFailed(
                "proxy closed the connection".into(),
            ));
        }
        head.push(byte[0]);
        if head.len() > MAX_CONNECT_RESPONSE {
            return Err(SttFailure::ProxyFailed("oversized proxy reply".into()));
        }
    }
    check_connect_response(&head)?;
    Ok(tcp)
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>, SttFailure> {
    use rustls_platform_verifier::BuilderVerifierExt;
    // ring avoids aws-lc's C/CMake toolchain on every platform; it lacks only post-quantum
    // key exchange, which Deepgram does not require.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| SttFailure::TlsFailed(e.to_string()))?
        .with_platform_verifier()
        .map_err(|e| SttFailure::TlsFailed(e.to_string()))?
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

async fn tls(
    tcp: TcpStream,
    host: &str,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, SttFailure> {
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|e| SttFailure::TlsFailed(format!("bad server name: {e}")))?;
    tokio_rustls::TlsConnector::from(tls_config()?)
        .connect(name, tcp)
        .await
        .map_err(|e| SttFailure::TlsFailed(e.to_string()))
}

async fn handshake(
    req: &ConnectRequest,
    stream: Stream,
) -> Result<WebSocketStream<Stream>, SttFailure> {
    let mut request = req
        .url
        .as_str()
        .into_client_request()
        .map_err(|e| SttFailure::Internal(format!("bad request: {e}")))?;
    let mut auth = HeaderValue::from_str(&req.api_key.header_value())
        .map_err(|_| SttFailure::Internal("API key contains invalid characters".into()))?;
    auth.set_sensitive(true);
    request.headers_mut().insert(header::AUTHORIZATION, auth);
    match tokio_tungstenite::client_async(request, stream).await {
        Ok((ws, _response)) => Ok(ws),
        Err(WsError::Http(resp)) => {
            let status = resp.status().as_u16();
            let body = resp.body().as_deref().unwrap_or_default();
            Err(map_handshake_status(status, body))
        }
        Err(WsError::Tls(e)) => Err(SttFailure::TlsFailed(e.to_string())),
        Err(e) => Err(SttFailure::Network(e.to_string())),
    }
}

/// Maps a rejected handshake to a failure (STT-26): 401/403 key, 402 credit, 400 settings;
/// 408/429/5xx are retryable server errors.
pub fn map_handshake_status(status: u16, body: &[u8]) -> SttFailure {
    let reason = handshake_reason(body);
    let lower = reason.to_ascii_lowercase();
    match status {
        401 | 403 => SttFailure::KeyRejected,
        402 => SttFailure::NoCredit,
        _ if lower.contains("credit")
            || lower.contains("insufficient funds")
            || lower.contains("balance") =>
        {
            SttFailure::NoCredit
        }
        408 | 429 => SttFailure::ServerError(status),
        400..=499 => SttFailure::BadRequest(reason),
        _ => SttFailure::ServerError(status),
    }
}

struct WsSocket {
    ws: WebSocketStream<Stream>,
}

impl Socket for WsSocket {
    fn send(&mut self, msg: Outgoing) -> BoxFuture<'_, Result<(), SocketError>> {
        Box::pin(async move {
            let m = match msg {
                Outgoing::Audio(b) => Message::Binary(b.into()),
                Outgoing::Text(t) => Message::Text(t.into()),
            };
            self.ws
                .send(m)
                .await
                .map_err(|e| SocketError(e.to_string()))
        })
    }

    fn recv(&mut self) -> BoxFuture<'_, Option<Result<Incoming, SocketError>>> {
        Box::pin(async move {
            loop {
                match self.ws.next().await? {
                    Ok(Message::Text(t)) => return Some(Ok(Incoming::Text(t.as_str().to_owned()))),
                    Ok(Message::Close(frame)) => {
                        let (code, reason) = match frame {
                            Some(f) => (Some(u16::from(f.code)), f.reason.as_str().to_owned()),
                            None => (None, String::new()),
                        };
                        return Some(Ok(Incoming::Closed { code, reason }));
                    }
                    Ok(_) => continue, // binary/ping/pong: pings are answered by tungstenite
                    Err(WsError::ConnectionClosed | WsError::AlreadyClosed) => return None,
                    Err(e) => return Some(Err(SocketError(e.to_string()))),
                }
            }
        })
    }

    fn close(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.ws.close(None).await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_status_mapping() {
        assert_eq!(map_handshake_status(401, b""), SttFailure::KeyRejected);
        assert_eq!(map_handshake_status(403, b"{}"), SttFailure::KeyRejected);
        let body402 = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/deepgram/handshake_402.json"
        ));
        assert_eq!(map_handshake_status(402, body402), SttFailure::NoCredit);
        let body400 = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/deepgram/handshake_400.json"
        ));
        assert_eq!(
            map_handshake_status(400, body400),
            SttFailure::BadRequest("Invalid query string: unknown model 'nova-9'.".into())
        );
        assert_eq!(
            map_handshake_status(400, body402),
            SttFailure::NoCredit,
            "credit message on a 400"
        );
        assert_eq!(map_handshake_status(503, b""), SttFailure::ServerError(503));
        assert_eq!(map_handshake_status(429, b""), SttFailure::ServerError(429));
        assert!(map_handshake_status(503, b"").is_retryable());
        assert!(!map_handshake_status(400, b"x").is_retryable());
    }

    #[tokio::test]
    async fn a_lookup_without_an_answer_does_not_hold_up_the_connection() {
        let here = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = here.local_addr().unwrap();
        let asked = std::time::Instant::now();
        let tcp = reach(vec![at], std::future::pending()).await.unwrap();
        assert_eq!(tcp.peer_addr().unwrap(), at);
        assert!(asked.elapsed() < Duration::from_secs(3));
        assert!(reach(vec![at], async { Err(SttFailure::DnsFailed) }).await.is_ok(), "nor does one that fails");
        // A new address wins over the one found before, and is all there is the first time.
        let gone = SocketAddr::from(([127, 0, 0, 1], 1));
        assert!(reach(vec![gone], async { Ok(vec![at]) }).await.is_ok());
        assert!(reach(Vec::new(), async { Ok(vec![at]) }).await.is_ok());
        assert!(matches!(reach(Vec::new(), async { Err(SttFailure::DnsFailed) }).await, Err(SttFailure::DnsFailed)));
        // The address found before is gone and the lookup takes its time.
        let slow = async {
            tokio::time::sleep(Duration::from_millis(700)).await;
            Ok(vec![at])
        };
        assert!(reach(vec![gone], slow).await.is_ok());
    }

    #[test]
    fn endpoint_parsing() {
        let t = target("wss://api.deepgram.com/v1/listen?model=nova-3").unwrap();
        assert_eq!(
            (t.host.as_str(), t.port, t.tls),
            ("api.deepgram.com", 443, true)
        );
        let t = target("ws://127.0.0.1:9000/v1/listen").unwrap();
        assert_eq!((t.port, t.tls), (9000, false));
        assert!(target("https://api.deepgram.com").is_err());
    }

    #[test]
    fn tls_config_uses_platform_verifier() {
        assert!(tls_config().is_ok());
    }
}
