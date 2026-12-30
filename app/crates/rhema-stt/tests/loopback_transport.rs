//! The real WebSocket transport against mock servers on 127.0.0.1 (no external network).

use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use rhema_stt::net::WsTransport;
use rhema_stt::transport::{ConnectRequest, Incoming, Outgoing, Transport};
use rhema_stt::{ApiKey, ProxyConfig, ProxyTarget, SttFailure};

fn req(url: String, proxy: ProxyConfig) -> ConnectRequest {
    ConnectRequest {
        url,
        api_key: ApiKey::new("dg-loopback-key").unwrap(),
        proxy,
    }
}

/// Accepts one WebSocket, records the Authorization header, says hello, echoes the size of the
/// first binary frame back as text, then closes with 1011.
async fn serve_ws(stream: TcpStream, auth: Arc<Mutex<Option<String>>>) {
    let cb = move |r: &Request, resp: Response| {
        *auth.lock().unwrap() = r
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Ok(resp)
    };
    let mut ws = tokio_tungstenite::accept_hdr_async(stream, cb)
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"Metadata"}"#.into()))
        .await
        .unwrap();
    while let Some(Ok(m)) = ws.next().await {
        if let Message::Binary(b) = m {
            ws.send(Message::Text(format!("got {}", b.len()).into()))
                .await
                .unwrap();
            ws.send(Message::Close(Some(CloseFrame {
                code: CloseCode::Error,
                reason: "NET-0001".into(),
            })))
            .await
            .unwrap();
            break;
        }
    }
}

#[tokio::test]
async fn websocket_round_trip_with_auth_header() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let auth = Arc::new(Mutex::new(None));
    let a = auth.clone();
    tokio::spawn(async move {
        let (s, _) = listener.accept().await.unwrap();
        serve_ws(s, a).await;
    });
    let url = format!("ws://127.0.0.1:{port}/v1/listen?model=nova-3");
    let mut conn = WsTransport
        .connect(req(url, ProxyConfig::None))
        .await
        .unwrap();
    assert!(!conn.via_proxy);
    assert_eq!(
        auth.lock().unwrap().as_deref(),
        Some("Token dg-loopback-key")
    );
    assert_eq!(
        conn.socket.recv().await.unwrap().unwrap(),
        Incoming::Text(r#"{"type":"Metadata"}"#.into())
    );
    conn.socket
        .send(Outgoing::Audio(vec![0; 3_200]))
        .await
        .unwrap();
    assert_eq!(
        conn.socket.recv().await.unwrap().unwrap(),
        Incoming::Text("got 3200".into())
    );
    assert_eq!(
        conn.socket.recv().await.unwrap().unwrap(),
        Incoming::Closed {
            code: Some(1011),
            reason: "NET-0001".into()
        }
    );
}

async fn reply_once(listener: TcpListener, reply: &'static str) {
    let (mut s, _) = listener.accept().await.unwrap();
    let mut buf = [0u8; 4096];
    let _ = s.read(&mut buf).await;
    s.write_all(reply.as_bytes()).await.unwrap();
    let _ = s.shutdown().await;
}

#[tokio::test]
async fn handshake_rejections_map_to_failures() {
    for (reply, expected) in [
        (
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n",
            SttFailure::KeyRejected,
        ),
        (
            "HTTP/1.1 402 Payment Required\r\nContent-Type: application/json\r\nContent-Length: 34\r\n\r\n{\"err_msg\":\"no credits remaining\"}",
            SttFailure::NoCredit,
        ),
        (
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: 26\r\n\r\n{\"err_msg\":\"unknown model\"}",
            SttFailure::BadRequest("unknown model".into()),
        ),
        (
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
            SttFailure::ServerError(503),
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(reply_once(listener, reply));
        let r = WsTransport
            .connect(req(
                format!("ws://127.0.0.1:{port}/v1/listen"),
                ProxyConfig::None,
            ))
            .await;
        assert_eq!(r.err(), Some(expected));
    }
}

#[tokio::test]
async fn refused_connection_is_a_retryable_network_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let err = WsTransport
        .connect(req(format!("ws://127.0.0.1:{port}/"), ProxyConfig::None))
        .await
        .err()
        .unwrap();
    assert!(matches!(err, SttFailure::Network(_)), "{err:?}");
    assert!(err.is_retryable());
}

/// A manual proxy: the CONNECT request carries Basic auth, then the tunnel is transparent.
#[tokio::test]
async fn tunnels_through_http_connect_proxy() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(String::new()));
    let s2 = seen.clone();
    tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b).await.unwrap();
            head.push(b[0]);
        }
        *s2.lock().unwrap() = String::from_utf8_lossy(&head).into_owned();
        s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await
            .unwrap();
        // Act as the far end of the tunnel.
        serve_ws(s, Arc::new(Mutex::new(None))).await;
    });
    let proxy = ProxyTarget::parse(&format!("http://media:pw@127.0.0.1:{port}")).unwrap();
    let mut conn = WsTransport
        .connect(req(
            "ws://deepgram.invalid:80/v1/listen".into(),
            ProxyConfig::Manual(proxy),
        ))
        .await
        .unwrap();
    let head = seen.lock().unwrap().clone();
    assert!(
        head.starts_with("CONNECT deepgram.invalid:80 HTTP/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("Proxy-Authorization: Basic bWVkaWE6cHc=\r\n"));
    assert!(
        !head.contains("dg-loopback-key"),
        "the API key never goes to the proxy in clear"
    );
    assert_eq!(
        conn.socket.recv().await.unwrap().unwrap(),
        Incoming::Text(r#"{"type":"Metadata"}"#.into())
    );
}

#[tokio::test]
async fn proxy_auth_failure_is_reported() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(reply_once(
        listener,
        "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n",
    ));
    let proxy = ProxyTarget::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let r = WsTransport
        .connect(req(
            "wss://api.deepgram.com/v1/listen".into(),
            ProxyConfig::Manual(proxy),
        ))
        .await;
    assert_eq!(
        r.err(),
        Some(SttFailure::ProxyFailed(
            "proxy authentication required".into()
        ))
    );
}
