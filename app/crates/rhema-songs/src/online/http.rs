//! The request to one of the sites: HTTP/1.1 over TLS checked by the system's certificate store.
//!
//! The connection lives inside the request's future. Dropping the future closes it, so a
//! cancelled search really stops.

use std::future::poll_fn;
use std::pin::{Pin, pin};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, ready};

use hyper::body::Body;
use hyper::header::{ACCEPT, CONNECTION, HOST, HeaderValue, LOCATION, RETRY_AFTER, USER_AGENT};
use hyper::{Request, rt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use super::{Ask, BoxFuture, Fetch, FetchError, MAX_ANSWER, Reply, Site};

/// lrclib.net and the two gospel sites. No key, no account, and only the typed words or the
/// address of the picked song are sent (SONG-122, SONG-123).
#[derive(Clone, Debug)]
pub struct LrcLib {
    agent: HeaderValue,
    tls: Arc<OnceLock<Arc<rustls::ClientConfig>>>,
}

impl LrcLib {
    /// Sends `lyrics-lookup/<version>` as the User-Agent and nothing else about the app or computer.
    pub fn new(version: &str) -> Self {
        Self::with_agent(&format!("lyrics-lookup/{version}"))
    }

    fn with_agent(agent: &str) -> Self {
        Self {
            agent: HeaderValue::from_str(agent)
                .unwrap_or_else(|_| HeaderValue::from_static("Rhema")),
            tls: Arc::new(OnceLock::new()),
        }
    }

    fn tls(&self) -> Result<Arc<rustls::ClientConfig>, FetchError> {
        if let Some(c) = self.tls.get() {
            return Ok(Arc::clone(c));
        }
        let c = tls_config().ok_or(FetchError::NotSecure)?;
        Ok(Arc::clone(self.tls.get_or_init(|| c)))
    }

    async fn request(&self, ask: Ask<'_>) -> Result<Reply, FetchError> {
        let host = ask.site().host();
        let target = ask.target().ok_or(FetchError::BadReply)?;
        let accept = match ask.site() {
            Site::LrcLib => "application/json",
            _ => "text/html",
        };
        let addresses: Vec<_> = tokio::net::lookup_host((host, 443))
            .await
            .map_err(|_| FetchError::NoConnection)?
            .collect();
        let tcp = TcpStream::connect(addresses.as_slice())
            .await
            .map_err(|_| FetchError::NoConnection)?;
        let name =
            rustls::pki_types::ServerName::try_from(host).map_err(|_| FetchError::NotSecure)?;
        let tls = tokio_rustls::TlsConnector::from(self.tls()?)
            .connect(name, tcp)
            .await
            .map_err(|_| FetchError::NotSecure)?;
        let request = Request::get(target)
            .header(HOST, host)
            .header(USER_AGENT, self.agent.clone())
            .header(ACCEPT, accept)
            .header(CONNECTION, "close")
            .body(String::new())
            .map_err(|_| FetchError::BadReply)?;
        exchange(tls, request).await
    }
}

impl Fetch for LrcLib {
    fn get<'a>(&'a self, ask: Ask<'a>) -> BoxFuture<'a, Result<Reply, FetchError>> {
        Box::pin(self.request(ask))
    }
}

fn tls_config() -> Option<Arc<rustls::ClientConfig>> {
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

/// One request and its whole answer on one connection.
async fn exchange<S>(stream: S, request: Request<String>) -> Result<Reply, FetchError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let lost = |_| FetchError::NoConnection;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(Stream(stream))
        .await
        .map_err(lost)?;
    let answer = async move {
        let response = sender.send_request(request).await.map_err(|e| {
            if e.is_parse() {
                FetchError::BadReply
            } else {
                FetchError::NoConnection
            }
        })?;
        let header = |name| {
            let value = response.headers().get(name)?;
            value.to_str().ok().map(str::to_owned)
        };
        let mut reply = Reply {
            status: response.status().as_u16(),
            retry_after: header(RETRY_AFTER),
            location: header(LOCATION),
            body: Vec::new(),
        };
        let mut body = pin!(response.into_body());
        if body.size_hint().lower() > MAX_ANSWER as u64 {
            return Err(FetchError::TooLarge);
        }
        while let Some(frame) = poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
            if let Ok(data) = frame.map_err(lost)?.into_data() {
                if reply.body.len() + data.len() > MAX_ANSWER {
                    return Err(FetchError::TooLarge);
                }
                reply.body.extend_from_slice(&data);
            }
        }
        Ok(reply)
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

/// A tokio stream as hyper reads it.
struct Stream<S>(S);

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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// Plays the server's side over an in-memory pipe.
    async fn talk(answer: Vec<u8>) -> (Result<Reply, FetchError>, String) {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let request = Request::get(Ask::Words("ọlọ́run & me").target().unwrap())
            .header(HOST, Site::LrcLib.host())
            .body(String::new())
            .unwrap();
        let serve = async move {
            let mut asked = Vec::new();
            while !asked.ends_with(b"\r\n\r\n") {
                let mut b = [0; 1024];
                let n = server.read(&mut b).await.unwrap();
                asked.extend_from_slice(&b[..n]);
            }
            let _ = server.write_all(&answer).await;
            String::from_utf8(asked).unwrap()
        };
        tokio::join!(exchange(client, request), serve)
    }

    #[tokio::test]
    async fn reads_sized_and_chunked_answers() {
        let (r, asked) = talk(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n[]".to_vec()).await;
        assert_eq!(
            (r.as_ref().unwrap().status, &r.unwrap().body[..]),
            (200, &b"[]"[..])
        );
        assert!(
            asked.starts_with(
                "GET /api/search?q=%E1%BB%8Dl%E1%BB%8D%CC%81run%20%26%20me HTTP/1.1\r\n"
            )
        );
        let chunked =
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1\r\n[\r\n1\r\n]\r\n0\r\n\r\n";
        assert_eq!(talk(chunked.to_vec()).await.0.unwrap().body, b"[]");
        let busy = b"HTTP/1.1 429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: 0\r\n\r\n";
        let r = talk(busy.to_vec()).await.0.unwrap();
        assert_eq!((r.status, r.retry_after.as_deref()), (429, Some("7")));
        let moved = b"HTTP/1.1 301 Moved\r\nlocation: /dawn-song/\r\ncontent-length: 0\r\n\r\n";
        let r = talk(moved.to_vec()).await.0.unwrap();
        assert_eq!(r.location.as_deref(), Some("/dawn-song/"));
    }

    #[tokio::test]
    async fn broken_and_huge_answers_are_errors() {
        assert_eq!(talk(Vec::new()).await.0, Err(FetchError::NoConnection));
        assert_eq!(
            talk(b"SSH-2.0-hello\r\n\r\n".to_vec()).await.0,
            Err(FetchError::BadReply)
        );
        let cut = b"HTTP/1.1 200 OK\r\ncontent-length: 50\r\n\r\n[";
        assert_eq!(talk(cut.to_vec()).await.0, Err(FetchError::NoConnection));
        let claims = b"HTTP/1.1 200 OK\r\ncontent-length: 999999999\r\n\r\n[";
        assert_eq!(talk(claims.to_vec()).await.0, Err(FetchError::TooLarge));
        // No length given: counted while reading.
        let mut endless = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        endless.resize(MAX_ANSWER + 100, b' ');
        assert_eq!(talk(endless).await.0, Err(FetchError::TooLarge));
    }

    #[test]
    fn agent_is_only_the_name_and_version() {
        assert_eq!(LrcLib::new("2.0.0").agent, "lyrics-lookup/2.0.0");
        assert_eq!(LrcLib::new("2\r\nX: y").agent, "Rhema");
        assert!(tls_config().is_some());
    }

    /// Needs the network, so it never runs by itself. Prints counts only.
    #[tokio::test]
    #[ignore = "asks lrclib.net"]
    async fn real_site() {
        let site = LrcLib::with_agent("lyrics-lookup-test/0.1");
        let found = super::super::Finder::new(Arc::new(site))
            .search("grace")
            .await
            .unwrap();
        println!("{} results", found.len());
        assert!(found.iter().all(|f| f.parts > 0));
    }
}
