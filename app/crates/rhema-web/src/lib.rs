//! HTTP/1.1 over TLS checked by the system's certificate store, and one kind of request: get a file,
//! from any place in it, a piece at a time.

#![forbid(unsafe_code)]

use std::fmt;
use std::future::poll_fn;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use hyper::body::Body;
use hyper::header::{CONNECTION, CONTENT_RANGE, HOST, RANGE, USER_AGENT};
use hyper::{Request, rt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::timeout;

/// To connect, and then between any two pieces.
const PATIENCE: Duration = Duration::from_secs(30);

/// The folder on the internet that files come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    secure: bool,
    host: String,
    port: u16,
    /// Begins with a slash and does not end with one, or is empty.
    path: String,
}

impl Site {
    /// `https://host[:port][/path]`. Plain `http` only for this computer, where nobody is in between.
    pub fn parse(url: &str) -> Option<Self> {
        let (secure, rest) = match url.strip_prefix("https://") {
            Some(r) => (true, r),
            None => (false, url.strip_prefix("http://")?),
        };
        let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, port) = match place.split_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (place, if secure { 443 } else { 80 }),
        };
        let plain = |s: &str, more: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c));
        let ok = !host.is_empty() && plain(host, "-.") && plain(path, "-._~/") && !path.contains("..");
        let here = matches!(host, "localhost" | "127.0.0.1");
        (ok && (secure || here)).then(|| Self { secure, host: host.to_owned(), port, path: path.trim_end_matches('/').to_owned() })
    }
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = if self.secure { "https" } else { "http" };
        write!(f, "{scheme}://{}:{}{}", self.host, self.port, self.path)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GetError {
    #[error("no connection")]
    NoConnection,
    #[error("the connection is not secure")]
    NotSecure,
    #[error("the server answered {0}")]
    Status(u16),
    #[error("the answer cannot be read")]
    BadReply,
    #[error("it could not be saved: {0}")]
    Save(#[from] std::io::Error),
}

/// What happens to a file as it comes in.
pub trait Take {
    /// The server sends from the beginning after all; what is there already is dropped.
    fn restart(&mut self) -> std::io::Result<()>;
    fn piece(&mut self, bytes: &[u8]) -> std::io::Result<()>;
}

/// Gets files from a [`Site`]. Says nothing about the app or the computer but `agent`.
#[derive(Clone)]
pub struct Getter {
    agent: String,
    tls: Arc<rustls::ClientConfig>,
}

impl Getter {
    pub fn new(agent: &str) -> Result<Self, GetError> {
        Ok(Self { agent: agent.to_owned(), tls: tls_config().ok_or(GetError::NotSecure)? })
    }

    /// `file` of `site`, from byte `from` on.
    pub async fn get(&self, site: &Site, file: &str, from: u64, take: &mut dyn Take) -> Result<(), GetError> {
        let tcp = timeout(PATIENCE, TcpStream::connect((site.host.as_str(), site.port)));
        let tcp = tcp.await.map_err(|_| GetError::NoConnection)?.map_err(|_| GetError::NoConnection)?;
        let mut request = Request::get(format!("{}/{file}", site.path))
            .header(HOST, format!("{}:{}", site.host, site.port))
            .header(USER_AGENT, &self.agent)
            .header(CONNECTION, "close");
        if from > 0 {
            request = request.header(RANGE, format!("bytes={from}-"));
        }
        let request = request.body(String::new()).map_err(|_| GetError::BadReply)?;
        if !site.secure {
            return receive(tcp, request, from, take).await;
        }
        let name = rustls::pki_types::ServerName::try_from(site.host.clone()).map_err(|_| GetError::NotSecure)?;
        let tls = timeout(PATIENCE, tokio_rustls::TlsConnector::from(self.tls.clone()).connect(name, tcp));
        let tls = tls.await.map_err(|_| GetError::NoConnection)?.map_err(|_| GetError::NotSecure)?;
        receive(tls, request, from, take).await
    }
}

async fn receive<S>(stream: S, request: Request<String>, from: u64, take: &mut dyn Take) -> Result<(), GetError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let lost = |_| GetError::NoConnection;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(Stream(stream)).await.map_err(lost)?;
    let answer = async move {
        let response = timeout(PATIENCE, sender.send_request(request)).await.map_err(|_| GetError::NoConnection)?;
        let response = response.map_err(|e| if e.is_parse() { GetError::BadReply } else { GetError::NoConnection })?;
        match response.status().as_u16() {
            200 if from > 0 => take.restart()?,
            200 => {}
            206 if from > 0 => {
                let begins = response.headers().get(CONTENT_RANGE).and_then(|r| r.to_str().ok());
                if !begins.is_some_and(|r| r.starts_with(&format!("bytes {from}-"))) {
                    return Err(GetError::BadReply);
                }
            }
            s => return Err(GetError::Status(s)),
        }
        let mut body = pin!(response.into_body());
        loop {
            let frame = timeout(PATIENCE, poll_fn(|cx| body.as_mut().poll_frame(cx)));
            let Some(frame) = frame.await.map_err(|_| GetError::NoConnection)? else { return Ok(()) };
            if let Ok(data) = frame.map_err(lost)?.into_data() {
                take.piece(&data)?;
            }
        }
    };
    let (mut answer, connection) = (pin!(answer), pin!(connection));
    tokio::select! {
        biased;
        r = &mut answer => return r,
        _ = connection => {}
    }
    // The connection is finished; what it delivered may still be waiting to be read.
    answer.await
}

pub fn tls_config() -> Option<Arc<rustls::ClientConfig>> {
    use rustls_platform_verifier::BuilderVerifierExt;
    // The same provider rhema-stt uses.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let c = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_platform_verifier()
        .ok()?
        .with_no_client_auth();
    Some(Arc::new(c))
}

/// A tokio stream as hyper reads it.
pub struct Stream<S>(pub S);

impl<S: AsyncRead + Unpin> rt::Read for Stream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut to: rt::ReadBufCursor<'_>,
    ) -> Poll<std::io::Result<()>> {
        let mut space = [0_u8; 8 * 1024];
        let n = to.remaining().min(space.len());
        let mut buf = ReadBuf::new(space.get_mut(..n).unwrap_or_default());
        ready!(Pin::new(&mut self.0).poll_read(cx, &mut buf))?;
        to.put_slice(buf.filled());
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> rt::Write for Stream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_secure_sites_or_this_computer() {
        let s = Site::parse("https://files.example.com/rhema/").unwrap();
        assert_eq!(s.to_string(), "https://files.example.com:443/rhema");
        assert_eq!(Site::parse("http://127.0.0.1:9000/rhema").unwrap().port, 9000);
        for bad in ["http://files.example.com/", "ftp://a/", "https://", "https://a b/", "https://u@h/", "https://h/../x", "http://127.0.0.1.example.com/"] {
            assert!(Site::parse(bad).is_none(), "{bad}");
        }
    }
}
