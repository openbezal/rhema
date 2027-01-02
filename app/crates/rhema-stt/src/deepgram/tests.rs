//! Deepgram client against a scripted fake socket, on tokio's paused (fake) clock.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rhema_audio::Frame;
use rhema_core::SessionRev;

use super::*;
use crate::event::Tagged;
use crate::provider::{RunId, StopOutcome};

enum Script {
    Accept { via_proxy: bool },
    Fail(SttFailure),
    Hang,
}

fn accept() -> Script {
    Script::Accept { via_proxy: false }
}

struct Server {
    to_client: Option<flume::Sender<Incoming>>,
    from_client: flume::Receiver<Outgoing>,
}

impl Server {
    fn say(&self, json: &str) {
        if let Some(tx) = &self.to_client {
            let _ = tx.send(Incoming::Text(json.to_owned()));
        }
    }

    fn close(&self, code: u16, reason: &str) {
        if let Some(tx) = &self.to_client {
            let _ = tx.send(Incoming::Closed {
                code: Some(code),
                reason: reason.into(),
            });
        }
    }

    fn eof(&mut self) {
        self.to_client = None;
    }

    fn sent(&self) -> Vec<Outgoing> {
        self.from_client.try_iter().collect()
    }
}

struct FakeSocket {
    rx: flume::Receiver<Incoming>,
    tx: flume::Sender<Outgoing>,
}

impl Socket for FakeSocket {
    fn send(&mut self, msg: Outgoing) -> BoxFuture<'_, Result<(), crate::transport::SocketError>> {
        Box::pin(async move {
            self.tx
                .send(msg)
                .map_err(|_| crate::transport::SocketError("server gone".into()))
        })
    }

    fn recv(&mut self) -> BoxFuture<'_, Option<Result<Incoming, crate::transport::SocketError>>> {
        Box::pin(async move { self.rx.recv_async().await.ok().map(Ok) })
    }

    fn close(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

struct FakeTransport {
    script: Mutex<VecDeque<Script>>,
    servers: flume::Sender<Server>,
    connects: AtomicUsize,
    urls: Mutex<Vec<String>>,
}

impl Transport for FakeTransport {
    fn connect(&self, req: ConnectRequest) -> BoxFuture<'_, Result<Connection, SttFailure>> {
        self.connects.fetch_add(1, Ordering::SeqCst);
        self.urls.lock().unwrap().push(req.url.clone());
        let next = self.script.lock().unwrap().pop_front();
        Box::pin(async move {
            match next {
                Some(Script::Accept { via_proxy }) => {
                    let (to_client, rx) = flume::unbounded();
                    let (tx, from_client) = flume::unbounded();
                    let _ = self.servers.send(Server {
                        to_client: Some(to_client),
                        from_client,
                    });
                    Ok(Connection {
                        socket: Box::new(FakeSocket { rx, tx }),
                        via_proxy,
                    })
                }
                Some(Script::Fail(f)) => Err(f),
                Some(Script::Hang) => std::future::pending().await,
                None => Err(SttFailure::Network("connection refused".into())),
            }
        })
    }
}

struct H {
    provider: Arc<DeepgramProvider>,
    transport: Arc<FakeTransport>,
    servers: flume::Receiver<Server>,
    audio_tx: flume::Sender<Frame>,
    audio_rx: flume::Receiver<Frame>,
    ev_tx: flume::Sender<Tagged<SttEvent>>,
    ev_rx: flume::Receiver<Tagged<SttEvent>>,
}

fn harness(script: Vec<Script>) -> H {
    let (stx, srx) = flume::unbounded();
    let transport = Arc::new(FakeTransport {
        script: Mutex::new(script.into()),
        servers: stx,
        connects: AtomicUsize::new(0),
        urls: Mutex::new(Vec::new()),
    });
    let provider = Arc::new(DeepgramProvider::with_transport(transport.clone()).jitter_seed(42));
    let (audio_tx, audio_rx) = flume::bounded(1_000);
    let (ev_tx, ev_rx) = flume::unbounded();
    H {
        provider,
        transport,
        servers: srx,
        audio_tx,
        audio_rx,
        ev_tx,
        ev_rx,
    }
}

impl H {
    fn cfg(&self) -> SttRunConfig {
        let mut c = SttRunConfig::new(SessionRev(5), ApiKey::new("dg-secret"));
        c.keyterms = vec!["First Samuel".into(), "Jesus".into()];
        c
    }

    fn spawn_start(
        &self,
        token: RunToken,
    ) -> tokio::task::JoinHandle<Result<RunHandle, SttStartError>> {
        let p = self.provider.clone();
        let (cfg, a, e) = (self.cfg(), self.audio_rx.clone(), self.ev_tx.clone());
        tokio::spawn(async move { p.start(cfg, a, e, token).await })
    }

    async fn server(&self) -> Server {
        self.servers.recv_async().await.unwrap()
    }

    /// Starts and confirms Live on the first socket.
    async fn live(&self) -> (RunHandle, Server) {
        let start = self.spawn_start(RunToken::new(RunId(9)));
        let server = self.server().await;
        server.say(&results(0.0, 0.5, "", false));
        let handle = start.await.unwrap().unwrap();
        (handle, server)
    }

    fn events(&self) -> Vec<SttEvent> {
        self.ev_rx.try_iter().map(|t| t.event).collect()
    }

    fn statuses(&self) -> Vec<SttStatus> {
        self.events()
            .into_iter()
            .filter_map(|e| {
                if let SttEvent::Status(s) = e {
                    Some(s)
                } else {
                    None
                }
            })
            .collect()
    }

    fn connects(&self) -> usize {
        self.transport.connects.load(Ordering::SeqCst)
    }

    async fn frames(&self, n: usize) {
        for _ in 0..n {
            self.audio_tx.send(Frame::silent(0)).unwrap();
        }
        settle().await;
    }
}

async fn settle() {
    sleep(Duration::from_millis(1)).await;
}

fn results(start: f64, dur: f64, text: &str, is_final: bool) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .enumerate()
        .map(|(i, w)| {
            let s = start + i as f64 * 0.1;
            format!(
                r#"{{"word":"{w}","start":{s},"end":{},"confidence":0.9,"punctuated_word":"{w}"}}"#,
                s + 0.1
            )
        })
        .collect();
    format!(
        r#"{{"type":"Results","channel_index":[0,1],"duration":{dur},"start":{start},"is_final":{is_final},"speech_final":{is_final},"channel":{{"alternatives":[{{"transcript":"{text}","confidence":0.93,"words":[{}]}}]}}}}"#,
        words.join(",")
    )
}

fn audio_bytes(sent: &[Outgoing]) -> Vec<usize> {
    sent.iter()
        .filter_map(|m| {
            if let Outgoing::Audio(b) = m {
                Some(b.len())
            } else {
                None
            }
        })
        .collect()
}

fn texts(sent: &[Outgoing]) -> Vec<String> {
    sent.iter()
        .filter_map(|m| {
            if let Outgoing::Text(t) = m {
                Some(t.clone())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn url_carries_params_and_keyterms_but_never_the_key() {
    let url = listen_url(
        DEEPGRAM_ENDPOINT,
        "en",
        &["First Samuel".into(), " ".into(), "Song of Songs".into()],
    );
    assert!(url.starts_with("wss://api.deepgram.com/v1/listen?model=nova-3&encoding=linear16&sample_rate=16000&channels=1&language=en"));
    for p in [
        "interim_results=true",
        "punctuate=true",
        "smart_format=true",
        "numerals=true",
        "endpointing=300",
        "utterance_end_ms=1000",
        "vad_events=true",
    ] {
        assert!(url.contains(p), "{p}");
    }
    assert!(url.contains("&keyterm=First%20Samuel&keyterm=Song%20of%20Songs"));
    assert_eq!(url.matches("keyterm=").count(), 2, "blank keyterms skipped");
    assert!(listen_url(DEEPGRAM_ENDPOINT, "yo", &[]).contains("&language=yo&"));
    assert!(listen_url(DEEPGRAM_ENDPOINT, "multi", &[]).contains("endpointing=100"));
}

#[tokio::test(start_paused = true)]
async fn live_only_after_first_results() {
    let h = harness(vec![accept()]);
    let start = h.spawn_start(RunToken::new(RunId(1)));
    let server = h.server().await;
    sleep(Duration::from_secs(5)).await;
    assert!(!start.is_finished(), "an open socket alone is not Live");
    assert_eq!(h.statuses(), vec![SttStatus::Connecting]);
    server.say(&results(0.0, 1.0, "in the beginning", false));
    let handle = start.await.unwrap().unwrap();
    let events: Vec<Tagged<SttEvent>> = h.ev_rx.try_iter().collect();
    assert!(
        events
            .iter()
            .all(|e| e.run == RunId(1) && e.session_rev == SessionRev(5))
    );
    assert!(
        events
            .iter()
            .any(|e| e.event == SttEvent::Status(SttStatus::Live))
    );
    assert!(events.iter().any(|e| matches!(&e.event, SttEvent::Partial { text, replayed: false, .. } if text == "in the beginning")));
    let url = h.transport.urls.lock().unwrap()[0].clone();
    assert!(!url.contains("dg-secret"));
    assert!(url.contains("keyterm=First%20Samuel"));
    assert_eq!(handle.stop().await, StopOutcome::Joined);
}

#[tokio::test(start_paused = true)]
async fn start_returns_after_confirm_timeout_without_claiming_live() {
    let h = harness(vec![accept()]);
    let start = h.spawn_start(RunToken::new(RunId(1)));
    let _server = h.server().await;
    let handle = start.await.unwrap().unwrap();
    assert_eq!(h.statuses(), vec![SttStatus::Connecting]);
    handle.stop().await;
}

#[tokio::test(start_paused = true)]
async fn audio_goes_out_in_100ms_chunks() {
    let h = harness(vec![accept()]);
    let (handle, server) = h.live().await;
    h.frames(12).await;
    assert_eq!(
        audio_bytes(&server.sent()),
        vec![3_200, 3_200],
        "5 frames × 320 samples × 2 bytes each"
    );
    handle.stop().await;
    // Stop flushes the remaining 2 frames before CloseStream.
    let sent = server.sent();
    assert_eq!(audio_bytes(&sent), vec![1_280]);
    assert_eq!(texts(&sent), vec![r#"{"type":"CloseStream"}"#]);
}

#[tokio::test(start_paused = true)]
async fn keepalive_after_3s_without_audio() {
    let h = harness(vec![accept()]);
    let (handle, server) = h.live().await;
    // Audio every 100 ms: no keepalive.
    for _ in 0..40 {
        h.frames(5).await;
        sleep(Duration::from_millis(100)).await;
    }
    assert!(texts(&server.sent()).is_empty());
    sleep(Duration::from_millis(3_100)).await;
    assert_eq!(texts(&server.sent()), vec![r#"{"type":"KeepAlive"}"#]);
    sleep(Duration::from_millis(3_000)).await;
    assert_eq!(texts(&server.sent()).len(), 1, "every 3 s while idle");
    handle.stop().await;
}

/// A8: a server-initiated close is a failure; reconnect within 1 s; Recovered only on Results.
#[tokio::test(start_paused = true)]
async fn server_close_reconnects_immediately() {
    let h = harness(vec![accept(), accept()]);
    let (handle, server) = h.live().await;
    h.events();
    let t = Instant::now();
    server.close(1011, "NET-0000: no audio received");
    let server2 = h.server().await;
    assert!(t.elapsed() < Duration::from_secs(1));
    settle().await;
    assert_eq!(
        h.statuses(),
        vec![SttStatus::Reconnecting {
            attempt: 1,
            next_in_ms: 0
        }]
    );
    sleep(Duration::from_secs(2)).await;
    assert!(h.statuses().is_empty(), "socket open is not recovery");
    server2.say(&results(0.0, 0.5, "", false));
    settle().await;
    assert_eq!(h.statuses(), vec![SttStatus::Recovered]);
    handle.stop().await;
}

#[tokio::test(start_paused = true)]
async fn eof_counts_as_failure() {
    let h = harness(vec![accept(), accept()]);
    let (handle, mut server) = h.live().await;
    server.eof();
    let _server2 = h.server().await;
    assert_eq!(h.connects(), 2);
    handle.stop().await;
}

#[tokio::test(start_paused = true)]
async fn backoff_schedule_then_offline_and_never_gives_up() {
    let mut script = vec![accept()];
    script.extend((0..8).map(|_| Script::Fail(SttFailure::Network("refused".into()))));
    script.push(accept());
    let h = harness(script);
    let (handle, server) = h.live().await;
    h.events();
    let t = Instant::now();
    server.close(1006, "");
    let server2 = h.server().await;
    let waited = t.elapsed();
    let statuses = h.statuses();
    let expected_base = [0u32, 500, 1_000, 2_000, 4_000];
    for (i, base) in expected_base.iter().enumerate() {
        let SttStatus::Reconnecting {
            attempt,
            next_in_ms,
        } = statuses[i]
        else {
            panic!("{:?}", statuses[i])
        };
        assert_eq!(attempt, i as u32 + 1);
        let (lo, hi) = (*base as f64 * 0.8, *base as f64 * 1.2);
        assert!(
            (lo..=hi).contains(&f64::from(next_in_ms)),
            "attempt {attempt}: {next_in_ms}"
        );
    }
    assert!(
        statuses[5..].iter().all(|s| *s
            == SttStatus::Offline {
                retry_every_ms: 10_000
            }),
        "{statuses:?}"
    );
    assert_eq!(statuses.len(), 9);
    assert_eq!(h.connects(), 10);
    // 0 + .5 + 1 + 2 + 4 + 8 + 10 + 10 + 10 = 45.5 s ± 20 %.
    assert!(
        waited > Duration::from_secs(36) && waited < Duration::from_secs(55),
        "{waited:?}"
    );
    server2.say(&results(0.0, 0.5, "", false));
    settle().await;
    assert_eq!(h.statuses(), vec![SttStatus::Recovered]);
    handle.stop().await;
}

#[tokio::test(start_paused = true)]
async fn attempt_counter_resets_after_30s_stable() {
    let h = harness(vec![accept(), accept(), accept(), accept()]);
    let (handle, server) = h.live().await;
    server.close(1006, "");
    let server2 = h.server().await;
    server2.say(&results(0.0, 0.5, "", false));
    sleep(Duration::from_secs(5)).await;
    h.events();
    // Dropped after 5 s: not stable, so this is attempt 2.
    server2.close(1006, "");
    let server3 = h.server().await;
    assert!(matches!(
        h.statuses()[0],
        SttStatus::Reconnecting { attempt: 2, .. }
    ));
    server3.say(&results(0.0, 0.5, "", false));
    sleep(Duration::from_secs(31)).await;
    h.events();
    // Delivered Results and stayed up 31 s: the counter resets, so attempt 1 again (immediate).
    server3.close(1006, "");
    let _server4 = h.server().await;
    assert_eq!(
        h.statuses()[0],
        SttStatus::Reconnecting {
            attempt: 1,
            next_in_ms: 0
        }
    );
    handle.stop().await;
}

/// A10: invalid key at start → specific failure at once, no retry loop.
#[tokio::test(start_paused = true)]
async fn auth_errors_fail_fast() {
    for f in [
        SttFailure::KeyRejected,
        SttFailure::NoCredit,
        SttFailure::BadRequest("unknown model".into()),
    ] {
        let h = harness(vec![Script::Fail(f.clone()), accept()]);
        let t = Instant::now();
        let r = h.spawn_start(RunToken::new(RunId(1))).await.unwrap();
        assert_eq!(r.err(), Some(SttStartError::Failed(f.clone())));
        assert_eq!(h.connects(), 1);
        assert!(t.elapsed() < Duration::from_millis(10));
        assert_eq!(
            h.statuses(),
            vec![SttStatus::Connecting, SttStatus::Failed(f)]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn missing_key_fails_without_connecting() {
    let h = harness(vec![accept()]);
    let r = h
        .provider
        .start(
            SttRunConfig::new(SessionRev(0), None),
            h.audio_rx.clone(),
            h.ev_tx.clone(),
            RunToken::new(RunId(1)),
        )
        .await;
    assert_eq!(r.err(), Some(SttStartError::Failed(SttFailure::NoApiKey)));
    assert_eq!(h.connects(), 0);
}

/// A11: DNS failure at start → one retry after 1 s, then Failed.
#[tokio::test(start_paused = true)]
async fn retryable_start_failure_retries_once() {
    let h = harness(vec![
        Script::Fail(SttFailure::DnsFailed),
        Script::Fail(SttFailure::DnsFailed),
        accept(),
    ]);
    let t = Instant::now();
    let r = h.spawn_start(RunToken::new(RunId(1))).await.unwrap();
    assert_eq!(r.err(), Some(SttStartError::Failed(SttFailure::DnsFailed)));
    assert_eq!(h.connects(), 2);
    let e = t.elapsed();
    assert!(
        e >= Duration::from_secs(1) && e < Duration::from_millis(1_100),
        "{e:?}"
    );

    let h = harness(vec![Script::Fail(SttFailure::ServerError(503)), accept()]);
    let start = h.spawn_start(RunToken::new(RunId(1)));
    let server = h.server().await;
    server.say(&results(0.0, 0.5, "", false));
    assert!(start.await.unwrap().is_ok());
}

#[tokio::test(start_paused = true)]
async fn connect_timeout_is_10s_per_attempt() {
    let h = harness(vec![Script::Hang, Script::Hang]);
    let t = Instant::now();
    let r = h.spawn_start(RunToken::new(RunId(1))).await.unwrap();
    assert_eq!(
        r.err(),
        Some(SttStartError::Failed(SttFailure::ConnectTimeout))
    );
    assert_eq!(t.elapsed(), Duration::from_secs(21));
}

/// A16: stop during Starting → "cancelled", nothing left running.
#[tokio::test(start_paused = true)]
async fn cancel_during_start() {
    let h = harness(vec![Script::Hang]);
    let token = RunToken::new(RunId(1));
    let start = h.spawn_start(token.clone());
    sleep(Duration::from_secs(1)).await;
    token.cancel();
    assert_eq!(start.await.unwrap().err(), Some(SttStartError::Cancelled));
}

#[tokio::test(start_paused = true)]
async fn auth_error_while_reconnecting_ends_the_run() {
    let h = harness(vec![
        accept(),
        Script::Fail(SttFailure::KeyRejected),
        accept(),
    ]);
    let (handle, server) = h.live().await;
    h.events();
    server.close(1006, "");
    sleep(Duration::from_secs(1)).await;
    assert_eq!(
        h.statuses(),
        vec![
            SttStatus::Reconnecting {
                attempt: 1,
                next_in_ms: 0
            },
            SttStatus::Failed(SttFailure::KeyRejected)
        ]
    );
    assert!(handle.is_finished());
    assert_eq!(h.connects(), 2);
}

#[tokio::test(start_paused = true)]
async fn credit_close_is_fatal() {
    let h = harness(vec![accept(), accept()]);
    let (handle, server) = h.live().await;
    h.events();
    server.close(1008, "Insufficient credits for this request");
    settle().await;
    assert_eq!(h.statuses(), vec![SttStatus::Failed(SttFailure::NoCredit)]);
    assert!(handle.is_finished());
    assert_eq!(h.connects(), 1);
}

#[tokio::test(start_paused = true)]
async fn via_proxy_is_reported_on_confirmation() {
    let h = harness(vec![Script::Accept { via_proxy: true }]);
    let (handle, _server) = h.live().await;
    assert_eq!(
        h.statuses(),
        vec![SttStatus::Connecting, SttStatus::ViaProxy, SttStatus::Live]
    );
    handle.stop().await;
}

#[tokio::test(start_paused = true)]
async fn malformed_and_unknown_messages_are_not_fatal() {
    let h = harness(vec![accept()]);
    let (handle, server) = h.live().await;
    h.events();
    server.say("{garbage");
    server.say(r#"{"type":"Warning","x":1}"#);
    server.say(r#"{"type":"SpeechStarted","channel":[0,1],"timestamp":1.25}"#);
    server.say(r#"{"type":"UtteranceEnd","channel":[0,1],"last_word_end":2.5}"#);
    server.say(&results(1.0, 1.0, "for God so loved", true));
    settle().await;
    let events = h.events();
    assert_eq!(events[0], SttEvent::SpeechStarted { audio_ms: 1_250 });
    assert_eq!(
        events[1],
        SttEvent::UtteranceEnd {
            last_word_end_ms: 2_500
        }
    );
    let SttEvent::Final {
        text,
        words,
        speech_final,
        audio_start_ms,
        audio_end_ms,
        replayed,
        ..
    } = &events[2]
    else {
        panic!("{events:?}")
    };
    assert_eq!(
        (
            text.as_str(),
            *speech_final,
            *audio_start_ms,
            *audio_end_ms,
            *replayed
        ),
        ("for God so loved", true, 1_000, 2_000, false)
    );
    assert_eq!(words.len(), 4);
    assert_eq!(h.connects(), 1);
    handle.stop().await;
}

/// STT-29 / A7: audio held while disconnected is replayed first; its text is marked `replayed`;
/// text already finalised before the drop is not repeated.
#[tokio::test(start_paused = true)]
async fn replay_is_marked_and_deduplicated() {
    let h = harness(vec![
        accept(),
        Script::Fail(SttFailure::Network("down".into())),
        accept(),
    ]);
    let (handle, server) = h.live().await;
    h.frames(50).await; // 0..1000 ms sent
    server.say(&results(0.0, 0.6, "in the beginning", true)); // finals up to 600 ms
    settle().await;
    h.events();
    server.close(1006, "");
    settle().await; // attempt 1 fails at once; attempt 2 waits ~500 ms
    h.frames(25).await; // 1000..1500 ms held
    let server2 = h.server().await;
    settle().await;
    // Replay: 600..1500 ms = 45 frames = 9 chunks.
    assert_eq!(audio_bytes(&server2.sent()), vec![3_200; 9]);
    h.frames(5).await; // live audio from 1500 ms
    assert_eq!(audio_bytes(&server2.sent()), vec![3_200]);
    // Socket time 0 = timeline 600 ms. A boundary fragment of "beginning" (ending within the
    // last final) is dropped; the rest is new text, marked replayed.
    server2.say(
        r#"{"type":"Results","duration":0.9,"start":0.0,"is_final":true,"speech_final":true,"channel":{"alternatives":[{"transcript":"ning God created","confidence":0.9,"words":[
            {"word":"ning","start":0.0,"end":0.005,"confidence":0.4,"punctuated_word":"ning"},
            {"word":"god","start":0.1,"end":0.4,"confidence":0.9,"punctuated_word":"God"},
            {"word":"created","start":0.4,"end":0.9,"confidence":0.9,"punctuated_word":"created"}]}]}}"#,
    );
    server2.say(&results(0.9, 0.3, "the heaven", false));
    settle().await;
    let events = h.events();
    let finals: Vec<(String, bool, u64)> = events
        .iter()
        .filter_map(|e| match e {
            SttEvent::Final {
                text,
                replayed,
                audio_start_ms,
                ..
            } => Some((text.clone(), *replayed, *audio_start_ms)),
            _ => None,
        })
        .collect();
    assert_eq!(finals, vec![("God created".to_owned(), true, 600)]);
    let partial_replayed = events.iter().find_map(|e| match e {
        SttEvent::Partial {
            replayed,
            audio_start_ms,
            ..
        } => Some((*replayed, *audio_start_ms)),
        _ => None,
    });
    assert_eq!(
        partial_replayed,
        Some((false, 1_500)),
        "live audio is not replay"
    );
    assert!(events.contains(&SttEvent::Status(SttStatus::Recovered)));
    handle.stop().await;
}

/// STT-43: stop sends CloseStream, admits trailing finals, then nothing more.
#[tokio::test(start_paused = true)]
async fn stop_drains_trailing_finals_then_goes_quiet() {
    let h = harness(vec![accept()]);
    let (handle, mut server) = h.live().await;
    h.events();
    let t = Instant::now();
    let stop = tokio::spawn(handle.stop());
    settle().await;
    assert_eq!(texts(&server.sent()), vec![r#"{"type":"CloseStream"}"#]);
    server.say(&results(3.0, 1.0, "amen", true));
    server.eof();
    assert_eq!(stop.await.unwrap(), StopOutcome::Joined);
    assert!(t.elapsed() < Duration::from_millis(100));
    let events = h.events();
    assert!(
        matches!(&events[..], [SttEvent::Final { text, .. }] if text == "amen"),
        "{events:?}"
    );
    server.say(&results(4.0, 1.0, "late", true));
    settle().await;
    assert!(h.events().is_empty(), "nothing admitted after stop returns");
}

#[tokio::test(start_paused = true)]
async fn stop_waits_at_most_2s_for_a_silent_server() {
    let h = harness(vec![accept()]);
    let (handle, _server) = h.live().await;
    let t = Instant::now();
    assert_eq!(handle.stop().await, StopOutcome::Joined);
    let e = t.elapsed();
    assert!(
        e >= Duration::from_secs(2) && e <= Duration::from_millis(2_600),
        "{e:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn stop_while_reconnecting_is_prompt() {
    let h = harness(
        (0..2)
            .map(|_| accept())
            .chain((0..20).map(|_| Script::Fail(SttFailure::Network("x".into()))))
            .collect(),
    );
    let (handle, server) = h.live().await;
    server.close(1006, "");
    let _ = h.server().await; // attempt 1 reconnects, then drop it again
    sleep(Duration::from_secs(6)).await;
    let connects = h.connects();
    let t = Instant::now();
    assert_eq!(handle.stop().await, StopOutcome::Joined);
    assert!(t.elapsed() < Duration::from_millis(600));
    sleep(Duration::from_secs(60)).await;
    assert_eq!(h.connects(), connects, "no reconnects after stop");
}

#[tokio::test(start_paused = true)]
async fn dropping_the_handle_cancels_the_run() {
    let h = harness(vec![accept()]);
    let (handle, server) = h.live().await;
    drop(handle);
    settle().await;
    assert_eq!(texts(&server.sent()), vec![r#"{"type":"CloseStream"}"#]);
}

/// A silently dead path (no EOF) is detected: audio sent, nothing back for 10 s → reconnect.
#[tokio::test(start_paused = true)]
async fn silent_dead_socket_is_treated_as_a_drop() {
    let h = harness(vec![accept(), accept()]);
    let (handle, _server) = h.live().await;
    h.events();
    let t = Instant::now();
    for _ in 0..120 {
        h.frames(5).await;
        sleep(Duration::from_millis(100)).await;
        if h.connects() == 2 {
            break;
        }
    }
    assert_eq!(h.connects(), 2, "reconnected");
    let e = t.elapsed();
    assert!(
        e >= Duration::from_secs(10) && e < Duration::from_secs(11),
        "{e:?}"
    );
    assert!(h.statuses().contains(&SttStatus::Reconnecting {
        attempt: 1,
        next_in_ms: 0
    }));
    handle.stop().await;
}

/// Replay audio survives a socket that fails while the replay is being sent.
#[tokio::test(start_paused = true)]
async fn replay_survives_a_socket_failing_mid_replay() {
    let h = harness(vec![
        accept(),
        Script::Fail(SttFailure::Network("down".into())),
        accept(),
        accept(),
    ]);
    let (handle, server) = h.live().await;
    h.frames(50).await;
    server.say(&results(0.0, 0.6, "in the beginning", true));
    settle().await;
    server.close(1006, "");
    settle().await;
    h.frames(25).await; // held while waiting for attempt 2
    let server2 = h.server().await;
    drop(server2); // every send on socket 2 fails
    let server3 = h.server().await;
    settle().await;
    assert_eq!(
        audio_bytes(&server3.sent()),
        vec![3_200; 9],
        "the full 600..1500 ms replay"
    );
    handle.stop().await;
}

/// Dropping the `start` future before confirmation cancels the run (STT-44).
#[tokio::test(start_paused = true)]
async fn dropping_start_cancels_the_run() {
    let h = harness(vec![accept(), accept()]);
    let start = h.spawn_start(RunToken::new(RunId(1)));
    let server = h.server().await;
    start.abort();
    let _ = start.await;
    settle().await;
    assert_eq!(texts(&server.sent()), vec![r#"{"type":"CloseStream"}"#]);
    sleep(Duration::from_secs(30)).await;
    assert_eq!(h.connects(), 1);
}

#[tokio::test(start_paused = true)]
async fn checking_a_key_sends_no_audio_and_tells_the_answers_apart() {
    let h = harness(vec![
        accept(),
        Script::Fail(SttFailure::KeyRejected),
        Script::Fail(SttFailure::NoCredit),
        Script::Hang,
    ]);
    let key = || ApiKey::new("dg-secret").unwrap();
    assert_eq!(h.provider.check_key(key()).await, Ok(()));
    assert!(h.server().await.sent().is_empty());
    assert_eq!(h.provider.check_key(key()).await, Err(SttFailure::KeyRejected));
    assert_eq!(h.provider.check_key(key()).await, Err(SttFailure::NoCredit));
    assert_eq!(h.provider.check_key(key()).await, Err(SttFailure::ConnectTimeout));
    assert!(h.transport.urls.lock().unwrap().iter().all(|u| !u.contains("secret")));
}
