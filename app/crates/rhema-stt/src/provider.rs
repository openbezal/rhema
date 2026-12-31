//! The provider seam (§4.3, STT-41, STT-43, STT-49).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rhema_audio::Frame;
pub use rhema_core::RunId;
use rhema_core::SessionRev;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::BoxFuture;
use crate::event::{SttEvent, SttFailure, Tagged};
use crate::key::ApiKey;
use crate::proxy::ProxyConfig;

/// Cancellation for one run. Cancelling stops new audio and reconnects; trailing finals are
/// still drained for up to 2 s under the same token (STT-43).
#[derive(Clone, Debug)]
pub struct RunToken {
    pub run: RunId,
    cancel: CancellationToken,
}

impl RunToken {
    pub fn new(run: RunId) -> Self {
        Self {
            run,
            cancel: CancellationToken::new(),
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Resolves once cancelled.
    pub async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }
}

/// Audio in: 20 ms 16 kHz frames from `rhema-audio`.
pub type AudioRx = flume::Receiver<Frame>;
/// Events out, tagged with session revision and run.
pub type SttTx = flume::Sender<Tagged<SttEvent>>;

/// Everything one run needs. The key comes from the caller (credential store lives elsewhere).
#[derive(Clone, Debug)]
pub struct SttRunConfig {
    pub session_rev: SessionRev,
    pub api_key: Option<ApiKey>,
    /// Deepgram `language` (default "en").
    pub language: String,
    /// Built by `rhema-detect` in priority order and already cut to Deepgram's limit (STT-24).
    pub keyterms: Vec<String>,
    pub proxy: ProxyConfig,
}

impl SttRunConfig {
    pub fn new(session_rev: SessionRev, api_key: Option<ApiKey>) -> Self {
        Self {
            session_rev,
            api_key,
            language: "en".into(),
            keyterms: Vec::new(),
            proxy: ProxyConfig::System,
        }
    }
}

/// A start did not produce a run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SttStartError {
    /// The token was cancelled while starting (STT-42).
    #[error("start was cancelled")]
    Cancelled,
    #[error(transparent)]
    Failed(#[from] SttFailure),
}

/// A speech-to-text engine.
pub trait SttProvider: Send + Sync {
    /// Stable id, e.g. "deepgram".
    fn id(&self) -> &'static str;

    /// Starts a run. Resolves once the run is Live (first Results), fails, or a confirmation
    /// timeout passes with the socket still open (status then stays Connecting). On error,
    /// nothing of the run is left running (STT-44).
    fn start(
        &self,
        cfg: SttRunConfig,
        audio: AudioRx,
        events: SttTx,
        token: RunToken,
    ) -> BoxFuture<'_, Result<RunHandle, SttStartError>>;

    /// Whatever makes the first start quicker, done when the app opens. Sends nothing to the service.
    fn prepare(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    /// Asks the service whether it accepts `key`, sending no audio (STT-34). Providers that need no
    /// key accept any.
    fn check_key(&self, _key: ApiKey) -> BoxFuture<'_, Result<(), SttFailure>> {
        Box::pin(async { Ok(()) })
    }
}

/// How a stop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    /// The run's task finished within the join timeout.
    Joined,
    /// The task outlived the timeout and was aborted (logged by name).
    Abandoned,
}

/// A running run. `stop` cancels, lets the provider send `CloseStream` and drain finals for up
/// to 2 s, then joins within the join timeout (STT-43). Dropping the handle cancels the run.
#[derive(Debug)]
pub struct RunHandle {
    token: RunToken,
    join: Option<JoinHandle<()>>,
    join_timeout: Duration,
    name: &'static str,
}

impl RunHandle {
    pub fn new(
        token: RunToken,
        join: JoinHandle<()>,
        join_timeout: Duration,
        name: &'static str,
    ) -> Self {
        Self {
            token,
            join: Some(join),
            join_timeout,
            name,
        }
    }

    pub fn run(&self) -> RunId {
        self.token.run
    }

    pub fn is_finished(&self) -> bool {
        self.join.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops the run. Once this returns, the run sends no more events.
    pub async fn stop(mut self) -> StopOutcome {
        self.token.cancel();
        let Some(mut join) = self.join.take() else {
            return StopOutcome::Joined;
        };
        match tokio::time::timeout(self.join_timeout, &mut join).await {
            Ok(_) => StopOutcome::Joined,
            Err(_) => {
                join.abort();
                let _ = join.await;
                tracing::error!(target: "stt", "{} run {} did not stop within {:?}; aborted", self.name, self.token.run.0, self.join_timeout);
                StopOutcome::Abandoned
            }
        }
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

/// Tags and sends events. Partials are lossy under back-pressure (the next one supersedes
/// them); finals and statuses are never dropped (STT-46).
#[derive(Clone, Debug)]
pub struct Emitter {
    tx: SttTx,
    session_rev: SessionRev,
    run: RunId,
    dropped_partials: Arc<AtomicU64>,
}

impl Emitter {
    pub fn new(tx: SttTx, session_rev: SessionRev, run: RunId) -> Self {
        Self {
            tx,
            session_rev,
            run,
            dropped_partials: Arc::default(),
        }
    }

    pub fn dropped_partials(&self) -> u64 {
        self.dropped_partials.load(Ordering::Relaxed)
    }

    pub async fn emit(&self, event: SttEvent) {
        let tagged = Tagged {
            session_rev: self.session_rev,
            run: self.run,
            at_ms: epoch_ms(),
            event,
        };
        if matches!(tagged.event, SttEvent::Partial { .. }) {
            if let Err(flume::TrySendError::Full(_)) = self.tx.try_send(tagged) {
                self.dropped_partials.fetch_add(1, Ordering::Relaxed);
            }
        } else {
            let _ = self.tx.send_async(tagged).await;
        }
    }
}

/// Host epoch milliseconds.
pub fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
