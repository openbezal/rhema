//! Deepgram nova-3 streaming client (STT-20..30, STT-43).

use std::sync::Arc;
use std::time::Duration;

use rhema_audio::Frame;
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::BoxFuture;
use crate::backoff::{ReconnectPolicy, status_for};
use crate::event::{SttEvent, SttFailure, SttStatus, Word};
use crate::key::ApiKey;
use crate::message::{DgMessage, DgResults, parse};
use crate::net::WsTransport;
use crate::provider::{
    AudioRx, Emitter, RunHandle, RunToken, SttProvider, SttRunConfig, SttStartError, SttTx,
    epoch_ms,
};
use crate::timeline::Timeline;
use crate::transport::{
    CONNECT_TIMEOUT, ConnectRequest, Connection, Incoming, Outgoing, Socket, Transport,
};

/// Production endpoint.
pub const DEEPGRAM_ENDPOINT: &str = "wss://api.deepgram.com/v1/listen";
/// Frames per audio chunk: 5 × 20 ms = 100 ms (STT-21).
pub const CHUNK_FRAMES: usize = 5;
const KEEPALIVE: &str = r#"{"type":"KeepAlive"}"#;
const CLOSE_STREAM: &str = r#"{"type":"CloseStream"}"#;

/// Time constants (spec values by default).
#[derive(Debug, Clone)]
pub struct DeepgramTimings {
    pub connect_timeout: Duration,
    /// Delay before the single retry of a failed start (STT-27).
    pub start_retry_after: Duration,
    /// `start` returns at the latest this long after the socket opened, even without Results.
    pub start_confirm: Duration,
    /// Send KeepAlive when no audio went out for this long (STT-22).
    pub keepalive_after: Duration,
    /// A connection that delivered Results and lasted this long resets the attempt count.
    pub stable_after: Duration,
    /// Wait for trailing finals after CloseStream (STT-43).
    pub drain: Duration,
    /// Join timeout for the run task on stop.
    pub join: Duration,
    /// Replay buffer length (STT-29).
    pub replay: Duration,
    /// Audio sent but no server message for this long: the socket is dead (no EOF on a
    /// silently dropped path), so treat it as a drop.
    pub response_timeout: Duration,
    /// A single send blocked this long (kernel buffer full on a dead path) is a drop.
    pub send_timeout: Duration,
}

impl Default for DeepgramTimings {
    fn default() -> Self {
        Self {
            connect_timeout: CONNECT_TIMEOUT,
            start_retry_after: Duration::from_secs(1),
            start_confirm: Duration::from_secs(10),
            keepalive_after: Duration::from_secs(3),
            stable_after: Duration::from_secs(30),
            drain: Duration::from_secs(2),
            join: Duration::from_secs(3),
            replay: Duration::from_secs(10),
            response_timeout: Duration::from_secs(10),
            send_timeout: Duration::from_secs(5),
        }
    }
}

/// Builds the listen URL (§4.4). The key is never part of it.
pub fn listen_url(base: &str, language: &str, keyterms: &[String]) -> String {
    let mut q: Vec<(&str, &str)> = vec![
        ("model", "nova-3"),
        ("encoding", "linear16"),
        ("sample_rate", "16000"),
        ("channels", "1"),
        ("language", language),
        ("interim_results", "true"),
        ("punctuate", "true"),
        ("smart_format", "true"),
        ("numerals", "true"),
        // Deepgram asks for a shorter pause when languages are mixed.
        ("endpointing", if language == "multi" { "100" } else { "300" }),
        ("utterance_end_ms", "1000"),
        ("vad_events", "true"),
    ];
    for k in keyterms {
        let k = k.trim();
        if !k.is_empty() {
            q.push(("keyterm", k));
        }
    }
    let query: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", pct(v))).collect();
    format!("{base}?{}", query.join("&"))
}

/// Percent-encodes everything but RFC 3986 unreserved characters (spaces become `%20`).
fn pct(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The Deepgram provider. Generic over the transport so tests can script the socket.
pub struct DeepgramProvider {
    transport: Arc<dyn Transport>,
    endpoint: String,
    timings: DeepgramTimings,
    rng_seed: Option<u64>,
}

impl Default for DeepgramProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DeepgramProvider {
    /// The production client: `wss://api.deepgram.com`, rustls + OS trust store.
    pub fn new() -> Self {
        Self::with_transport(Arc::new(WsTransport))
    }

    pub fn with_transport(transport: Arc<dyn Transport>) -> Self {
        Self {
            transport,
            endpoint: DEEPGRAM_ENDPOINT.into(),
            timings: DeepgramTimings::default(),
            rng_seed: None,
        }
    }

    /// Overrides the endpoint (mock servers).
    pub fn endpoint(mut self, url: impl Into<String>) -> Self {
        self.endpoint = url.into();
        self
    }

    pub fn timings(mut self, t: DeepgramTimings) -> Self {
        self.timings = t;
        self
    }

    /// Seeds the reconnect jitter (tests).
    pub fn jitter_seed(mut self, seed: u64) -> Self {
        self.rng_seed = Some(seed);
        self
    }

    async fn start_run(
        &self,
        cfg: SttRunConfig,
        audio: AudioRx,
        events: SttTx,
        token: RunToken,
    ) -> Result<RunHandle, SttStartError> {
        let emitter = Emitter::new(events, cfg.session_rev, token.run);
        tracing::info!(
            target: "stt",
            "deepgram start run {} (key: {}, keyterms: {}, proxy: {:?})",
            token.run.0,
            crate::key::ApiKey::describe(cfg.api_key.as_ref()),
            cfg.keyterms.len(),
            cfg.proxy
        );
        let Some(api_key) = cfg.api_key.clone() else {
            emitter
                .emit(SttEvent::Status(SttStatus::Failed(SttFailure::NoApiKey)))
                .await;
            return Err(SttFailure::NoApiKey.into());
        };
        let req = ConnectRequest {
            url: listen_url(&self.endpoint, &cfg.language, &cfg.keyterms),
            api_key,
            proxy: cfg.proxy.clone(),
        };
        emitter.emit(SttEvent::Status(SttStatus::Connecting)).await;

        let asked = Instant::now();
        let mut tries = 0;
        let conn = loop {
            tries += 1;
            let attempt =
                connect_with_timeout(&*self.transport, req.clone(), self.timings.connect_timeout);
            let result = tokio::select! {
                _ = token.cancelled() => return Err(SttStartError::Cancelled),
                r = attempt => r,
            };
            match result {
                Ok(c) => break c,
                Err(f) if f.is_retryable() && tries == 1 => {
                    tracing::warn!(target: "stt", "start failed ({f}); retrying once in {:?}", self.timings.start_retry_after);
                    tokio::select! {
                        _ = token.cancelled() => return Err(SttStartError::Cancelled),
                        _ = sleep(self.timings.start_retry_after) => {}
                    }
                }
                Err(f) => {
                    tracing::warn!(target: "stt", "start failed: {f}");
                    emitter
                        .emit(SttEvent::Status(SttStatus::Failed(f.clone())))
                        .await;
                    return Err(f.into());
                }
            }
        };

        tracing::info!(target: "stt", "deepgram run {} connected in {} ms, {} frames of sound waiting", token.run.0, asked.elapsed().as_millis(), audio.len());

        let (confirm_tx, confirm_rx) = oneshot::channel();
        let rng = self
            .rng_seed
            .map_or_else(fastrand::Rng::new, fastrand::Rng::with_seed);
        let run = Run {
            transport: self.transport.clone(),
            req,
            timings: self.timings.clone(),
            emitter,
            audio,
            token: token.clone(),
            timeline: Timeline::new(self.timings.replay.as_millis() as u64),
            policy: ReconnectPolicy::new(rng),
            confirm: Some(confirm_tx),
            audio_open: true,
            ever_live: false,
            malformed: 0,
            had_words: false,
        };
        let join = tokio::spawn(run.run(conn));
        // Built before awaiting, so dropping this future cancels the run (STT-44).
        let handle = RunHandle::new(token, join, self.timings.join, "deepgram");
        let confirmed = tokio::select! {
            r = confirm_rx => r,
            _ = sleep(self.timings.start_confirm) => Ok(Ok(())),
        };
        match confirmed {
            Ok(Ok(())) => Ok(handle),
            Ok(Err(f)) => {
                handle.stop().await;
                Err(f.into())
            }
            Err(_) => {
                handle.stop().await;
                Err(SttStartError::Cancelled)
            }
        }
    }
}

impl SttProvider for DeepgramProvider {
    fn id(&self) -> &'static str {
        "deepgram"
    }

    fn start(
        &self,
        cfg: SttRunConfig,
        audio: AudioRx,
        events: SttTx,
        token: RunToken,
    ) -> BoxFuture<'_, Result<RunHandle, SttStartError>> {
        Box::pin(self.start_run(cfg, audio, events, token))
    }

    fn prepare(&self) -> BoxFuture<'_, ()> {
        self.transport.prepare(&self.endpoint)
    }

    fn check_key(&self, key: ApiKey) -> BoxFuture<'_, Result<(), SttFailure>> {
        Box::pin(async move {
            // Deepgram answers the handshake with the key's standing, so this is the same request
            // a run starts with, closed before any audio.
            let req = ConnectRequest {
                url: listen_url(&self.endpoint, "en", &[]),
                api_key: key,
                proxy: SttRunConfig::new(rhema_core::SessionRev(0), None).proxy,
            };
            let limit = self.timings.connect_timeout;
            let mut conn = connect_with_timeout(&*self.transport, req, limit).await?;
            // The answer is in; how the goodbye goes does not matter.
            let _ = timeout(limit, conn.socket.close()).await;
            Ok(())
        })
    }
}

async fn connect_with_timeout(
    transport: &dyn Transport,
    req: ConnectRequest,
    limit: Duration,
) -> Result<Connection, SttFailure> {
    match timeout(limit, transport.connect(req)).await {
        Ok(r) => r,
        Err(_) => Err(SttFailure::ConnectTimeout),
    }
}

/// How one connection ended.
enum SessionEnd {
    /// Stop requested; already drained and closed.
    Stopped,
    /// Unrequested close/EOF/error: reconnect (STT-25). `stable`: delivered Results and lasted
    /// `stable_after`.
    Dropped { reason: String, stable: bool },
    /// Do not retry.
    Fatal(SttFailure),
}

/// A send that did not go through.
enum SendEnd {
    /// Stop was requested while sending; the socket is not drained.
    Stopped,
    Failed(String),
}

impl SendEnd {
    fn into_session_end(self, run: &Run, got_results: bool, opened: Instant) -> SessionEnd {
        match self {
            Self::Stopped => SessionEnd::Stopped,
            Self::Failed(reason) => run.dropped(reason, got_results, opened),
        }
    }
}

/// Groups 20 ms frames into 100 ms linear16 chunks.
#[derive(Default)]
struct Chunker {
    buf: Vec<u8>,
    frames: usize,
}

impl Chunker {
    fn push(&mut self, f: &Frame) -> Option<Vec<u8>> {
        self.buf.extend_from_slice(&f.to_le_bytes());
        self.frames += 1;
        (self.frames >= CHUNK_FRAMES).then(|| self.take())
    }

    fn flush(&mut self) -> Option<Vec<u8>> {
        (self.frames > 0).then(|| self.take())
    }

    fn take(&mut self) -> Vec<u8> {
        self.frames = 0;
        std::mem::take(&mut self.buf)
    }
}

struct Run {
    transport: Arc<dyn Transport>,
    req: ConnectRequest,
    timings: DeepgramTimings,
    emitter: Emitter,
    audio: AudioRx,
    token: RunToken,
    timeline: Timeline,
    policy: ReconnectPolicy,
    /// Tells `start` the run is Live (or failed before it got there).
    confirm: Option<oneshot::Sender<Result<(), SttFailure>>>,
    audio_open: bool,
    /// Live was reported once; later confirmations are "Recovered".
    ever_live: bool,
    malformed: u64,
    /// Unfinished words came for the phrase now being heard.
    had_words: bool,
}

impl Run {
    async fn run(mut self, first: Connection) {
        let mut conn = first;
        let mut first_socket = true;
        loop {
            match self.session(conn, first_socket).await {
                SessionEnd::Stopped => break,
                SessionEnd::Fatal(f) => {
                    self.fail(f).await;
                    break;
                }
                SessionEnd::Dropped { reason, stable } => {
                    tracing::warn!(target: "stt", "deepgram connection dropped: {reason}");
                    if stable {
                        self.policy.reset();
                    }
                    self.timeline.disconnected();
                    match self.reconnect().await {
                        Some(c) => {
                            conn = c;
                            first_socket = false;
                        }
                        None => break,
                    }
                }
            }
        }
        tracing::info!(
            target: "stt",
            "deepgram run {} ended (malformed messages: {}, partials dropped: {})",
            self.token.run.0,
            self.malformed,
            self.emitter.dropped_partials()
        );
    }

    async fn fail(&mut self, f: SttFailure) {
        tracing::warn!(target: "stt", "deepgram run failed: {f}");
        if let Some(c) = self.confirm.take() {
            let _ = c.send(Err(f.clone()));
        }
        self.emitter
            .emit(SttEvent::Status(SttStatus::Failed(f)))
            .await;
    }

    async fn status(&self, s: SttStatus) {
        if !self.token.is_cancelled() {
            self.emitter.emit(SttEvent::Status(s)).await;
        }
    }

    /// Runs one connection until it ends.
    async fn session(&mut self, conn: Connection, first_socket: bool) -> SessionEnd {
        let Connection {
            mut socket,
            via_proxy,
        } = conn;
        let opened = Instant::now();
        let mut got_results = false;
        let mut chunk = Chunker::default();
        let mut last_audio = Instant::now();
        // First audio sent since the last server message (liveness check).
        let mut unanswered_since: Option<Instant> = None;

        let replay = self.timeline.connected(first_socket);
        for (i, (ms, frame)) in replay.iter().copied().enumerate() {
            // Recorded before sending: on failure, `disconnected()` puts sent-but-unconfirmed
            // frames back, and the rest are requeued, so no replay audio is lost.
            self.timeline.sent(ms, frame);
            if let Some(bytes) = chunk.push(&frame) {
                match self.send(&mut *socket, Outgoing::Audio(bytes)).await {
                    Ok(()) => {
                        unanswered_since.get_or_insert_with(Instant::now);
                    }
                    Err(end) => {
                        self.timeline.requeue(&replay[i + 1..]);
                        return end.into_session_end(self, false, opened);
                    }
                }
            }
        }

        loop {
            let keepalive_at = last_audio + self.timings.keepalive_after;
            let dead_at = unanswered_since.map(|t| t + self.timings.response_timeout);
            tokio::select! {
                biased;
                _ = self.token.cancelled() => {
                    self.drain(&mut *socket, &mut chunk).await;
                    return SessionEnd::Stopped;
                }
                msg = socket.recv() => {
                if matches!(msg, Some(Ok(_))) {
                    unanswered_since = None;
                }
                match msg {
                    None => return self.dropped("connection closed (EOF)".into(), got_results, opened),
                    Some(Err(e)) => return self.dropped(format!("socket error: {e}"), got_results, opened),
                    Some(Ok(Incoming::Closed { code, reason })) => {
                        if let Some(f) = close_is_fatal(&reason) {
                            return SessionEnd::Fatal(f);
                        }
                        let code = code.map_or_else(|| "no code".to_owned(), |c| c.to_string());
                        return self.dropped(format!("Deepgram closed the connection ({code}: {reason})"), got_results, opened);
                    }
                    Some(Ok(Incoming::Text(text))) => {
                        if self.handle_text(&text).await && !got_results {
                            got_results = true;
                            if via_proxy {
                                self.status(SttStatus::ViaProxy).await;
                            }
                            self.status(if self.ever_live { SttStatus::Recovered } else { SttStatus::Live }).await;
                            self.ever_live = true;
                            if let Some(c) = self.confirm.take() {
                                let _ = c.send(Ok(()));
                            }
                        }
                    }
                }
                },
                frame = self.audio.recv_async(), if self.audio_open => match frame {
                    Ok(frame) => {
                        let ms = self.timeline.stamp();
                        self.timeline.sent(ms, frame);
                        if let Some(bytes) = chunk.push(&frame) {
                            if let Err(end) = self.send(&mut *socket, Outgoing::Audio(bytes)).await {
                                return end.into_session_end(self, got_results, opened);
                            }
                            last_audio = Instant::now();
                            unanswered_since.get_or_insert(last_audio);
                            tracing::debug!(target: "lat", "[LAT] audio_chunk_sent run={} at={}", self.token.run.0, epoch_ms());
                        }
                    }
                    Err(_) => {
                        tracing::warn!(target: "stt", "audio source closed; keeping the socket alive");
                        self.audio_open = false;
                    }
                },
                _ = sleep_until(dead_at.unwrap_or(keepalive_at)), if dead_at.is_some() => {
                    let secs = self.timings.response_timeout.as_secs();
                    return self.dropped(format!("no response from Deepgram for {secs} s"), got_results, opened);
                }
                _ = sleep_until(keepalive_at) => {
                    if let Err(end) = self.send(&mut *socket, Outgoing::Text(KEEPALIVE.into())).await {
                        return end.into_session_end(self, got_results, opened);
                    }
                    last_audio = Instant::now();
                    tracing::debug!(target: "stt", "keepalive sent");
                }
            }
        }
    }

    /// Sends with a timeout, racing stop; a wedged socket never blocks the run.
    async fn send(&self, socket: &mut dyn Socket, msg: Outgoing) -> Result<(), SendEnd> {
        tokio::select! {
            biased;
            _ = self.token.cancelled() => Err(SendEnd::Stopped),
            r = timeout(self.timings.send_timeout, socket.send(msg)) => match r {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) => Err(SendEnd::Failed(format!("send failed: {e}"))),
                Err(_) => Err(SendEnd::Failed(format!("send blocked for {:?}", self.timings.send_timeout))),
            },
        }
    }

    fn dropped(&self, reason: String, got_results: bool, opened: Instant) -> SessionEnd {
        SessionEnd::Dropped {
            reason,
            stable: got_results && opened.elapsed() >= self.timings.stable_after,
        }
    }

    /// STT-43: flush, CloseStream, admit trailing finals for up to `drain`, close.
    async fn drain(&mut self, socket: &mut dyn Socket, chunk: &mut Chunker) {
        let limit = self.timings.send_timeout.min(self.timings.drain);
        if let Some(bytes) = chunk.flush() {
            let _ = timeout(limit, socket.send(Outgoing::Audio(bytes))).await;
        }
        let _ = timeout(limit, socket.send(Outgoing::Text(CLOSE_STREAM.into()))).await;
        let deadline = Instant::now() + self.timings.drain;
        loop {
            tokio::select! {
                _ = sleep_until(deadline) => {
                    tracing::debug!(target: "stt", "drain timed out");
                    break;
                }
                msg = socket.recv() => match msg {
                    Some(Ok(Incoming::Text(text))) => {
                        self.handle_text(&text).await;
                    }
                    _ => break,
                },
            }
        }
        let _ = timeout(Duration::from_millis(500), socket.close()).await;
    }

    /// Reconnects until it works, stop is requested, or a non-retryable error. Audio arriving
    /// meanwhile is held for replay.
    async fn reconnect(&mut self) -> Option<Connection> {
        loop {
            let (attempt, delay) = self.policy.next_attempt();
            self.status(status_for(attempt, delay)).await;
            if !self.hold_audio_for(sleep(delay)).await {
                return None;
            }
            tracing::info!(target: "stt", "reconnect attempt {attempt}");
            let (transport, req, limit) = (
                self.transport.clone(),
                self.req.clone(),
                self.timings.connect_timeout,
            );
            let connect = async move { connect_with_timeout(&*transport, req, limit).await };
            let result = self.hold_audio_while(connect).await?;
            match result {
                Ok(c) => return Some(c),
                Err(f) if !f.is_retryable() => {
                    self.fail(f).await;
                    return None;
                }
                Err(f) => tracing::warn!(target: "stt", "reconnect attempt {attempt} failed: {f}"),
            }
        }
    }

    async fn hold_audio_for(&mut self, wait: impl Future<Output = ()>) -> bool {
        self.hold_audio_while(wait).await.is_some()
    }

    /// Drives `fut` while holding incoming audio; `None` if stop was requested.
    async fn hold_audio_while<T>(&mut self, fut: impl Future<Output = T>) -> Option<T> {
        let mut fut = std::pin::pin!(fut);
        loop {
            tokio::select! {
                biased;
                _ = self.token.cancelled() => return None,
                r = &mut fut => return Some(r),
                frame = self.audio.recv_async(), if self.audio_open => match frame {
                    Ok(frame) => {
                        let ms = self.timeline.stamp();
                        self.timeline.hold(ms, frame);
                    }
                    Err(_) => self.audio_open = false,
                },
            }
        }
    }

    /// Handles one text frame; returns true for a `Results` message.
    async fn handle_text(&mut self, text: &str) -> bool {
        match parse(text) {
            Ok(DgMessage::Results(r)) => {
                self.results(r).await;
                true
            }
            Ok(DgMessage::UtteranceEnd(u)) => {
                let last_word_end_ms = self.timeline.to_ms(u.last_word_end);
                self.emitter
                    .emit(SttEvent::UtteranceEnd { last_word_end_ms })
                    .await;
                false
            }
            Ok(DgMessage::SpeechStarted(s)) => {
                let audio_ms = self.timeline.to_ms(s.timestamp);
                self.emitter
                    .emit(SttEvent::SpeechStarted { audio_ms })
                    .await;
                false
            }
            Ok(DgMessage::Metadata(m)) => {
                tracing::debug!(target: "stt", "deepgram metadata: {}", m.get("request_id").and_then(|v| v.as_str()).unwrap_or("?"));
                false
            }
            Ok(DgMessage::Error(e)) => {
                tracing::warn!(target: "stt", "deepgram error: {:?} {:?} {:?}", e.variant, e.description, e.message);
                false
            }
            Ok(DgMessage::Unknown) => {
                tracing::debug!(target: "stt", "ignoring unknown deepgram message type");
                false
            }
            Err(e) => {
                self.malformed += 1;
                tracing::warn!(target: "stt", "malformed deepgram message #{}: {e}", self.malformed);
                false
            }
        }
    }

    async fn results(&mut self, r: DgResults) {
        let Some(alt) = r.best() else { return };
        let start_ms = self.timeline.to_ms(r.start);
        let end_ms = self.timeline.to_ms(r.start + r.duration);
        let replayed = self.timeline.is_replayed(start_ms);
        let mut words: Vec<Word> = alt
            .words
            .iter()
            .map(|w| Word {
                text: w.word.clone(),
                punctuated: w.punctuated_word.clone(),
                start_ms: self.timeline.to_ms(w.start),
                end_ms: self.timeline.to_ms(w.end),
                confidence: w.confidence as f32,
            })
            .collect();
        let mut text = alt.transcript.trim().to_owned();
        // Replay may re-transcribe audio already finalised before the drop (STT-30).
        if words.iter().any(|w| self.timeline.already_final(w.end_ms)) {
            words.retain(|w| !self.timeline.already_final(w.end_ms));
            text = words
                .iter()
                .map(|w| w.punctuated.as_deref().unwrap_or(&w.text))
                .collect::<Vec<_>>()
                .join(" ");
        }
        let had_words = self.had_words;
        self.had_words = !r.is_final && (had_words || !text.is_empty());
        if text.is_empty() {
            // Times only: what was said is never logged.
            if r.is_final && end_ms >= start_ms + 2_000 {
                tracing::info!(target: "stt", "no words from {:.1} s to {:.1} s{}", start_ms as f64 / 1000.0, end_ms as f64 / 1000.0, if had_words { ", though there were some at first" } else { "" });
            }
            return;
        }
        let at = epoch_ms();
        if r.is_final {
            tracing::debug!(target: "lat", "[LAT] final_rx run={} at={at}", self.token.run.0);
            self.timeline.final_emitted(end_ms);
            self.emitter
                .emit(SttEvent::Final {
                    text,
                    words,
                    confidence: alt.confidence as f32,
                    speech_final: r.speech_final,
                    audio_start_ms: start_ms,
                    audio_end_ms: end_ms,
                    replayed,
                })
                .await;
        } else {
            tracing::debug!(target: "lat", "[LAT] partial_rx run={} at={at}", self.token.run.0);
            self.emitter
                .emit(SttEvent::Partial {
                    text,
                    words,
                    audio_start_ms: start_ms,
                    audio_end_ms: end_ms,
                    replayed,
                })
                .await;
        }
    }
}

/// A server close that means "stop retrying" (account out of credit, key revoked).
fn close_is_fatal(reason: &str) -> Option<SttFailure> {
    let r = reason.to_ascii_lowercase();
    if r.contains("credit") || r.contains("insufficient funds") || r.contains("payment") {
        Some(SttFailure::NoCredit)
    } else if r.contains("invalid credentials")
        || r.contains("unauthorized")
        || r.contains("api key")
    {
        Some(SttFailure::KeyRejected)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
