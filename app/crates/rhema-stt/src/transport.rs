//! The WebSocket seam. [`crate::net::WsTransport`] is the real one; tests use a scripted fake.

use std::time::Duration;

use crate::BoxFuture;
use crate::event::SttFailure;
use crate::key::ApiKey;
use crate::proxy::ProxyConfig;

/// Client → server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// linear16 little-endian audio.
    Audio(Vec<u8>),
    /// A control message (`KeepAlive`, `CloseStream`).
    Text(String),
}

/// Server → client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Text(String),
    /// A close frame. Unless Rhema asked for it, this is a failure (STT-25).
    Closed {
        code: Option<u16>,
        reason: String,
    },
}

/// A socket-level error after the handshake.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SocketError(pub String);

/// One open WebSocket.
pub trait Socket: Send {
    fn send(&mut self, msg: Outgoing) -> BoxFuture<'_, Result<(), SocketError>>;
    /// Next message; `None` is EOF. Must be cancel-safe (it is raced in `select!`).
    fn recv(&mut self) -> BoxFuture<'_, Option<Result<Incoming, SocketError>>>;
    /// Closes the socket (best effort).
    fn close(&mut self) -> BoxFuture<'_, ()>;
}

/// What to connect to.
#[derive(Debug, Clone)]
pub struct ConnectRequest {
    pub url: String,
    pub api_key: ApiKey,
    pub proxy: ProxyConfig,
}

/// An established connection.
pub struct Connection {
    pub socket: Box<dyn Socket>,
    /// Connected through the system proxy after the direct attempt failed (STT-31).
    pub via_proxy: bool,
}

/// Opens WebSockets. The caller applies the connect timeout.
pub trait Transport: Send + Sync + 'static {
    fn connect(&self, req: ConnectRequest) -> BoxFuture<'_, Result<Connection, SttFailure>>;

    /// Finds out where `url` is, ahead of the first connection. Nothing is sent there.
    fn prepare(&self, _url: &str) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// Connect timeout per attempt (STT-27).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
