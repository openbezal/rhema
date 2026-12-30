//! Events, statuses and failure reasons (§4.3, §4.5).

use rhema_core::SessionRev;

use crate::provider::RunId;

/// Every provider event is wrapped with the session revision and run that produced it
/// (STT-41, STT-61). `at_ms` is host epoch ms when the event was created.
#[derive(Debug, Clone, PartialEq)]
pub struct Tagged<T> {
    pub session_rev: SessionRev,
    pub run: RunId,
    pub at_ms: u64,
    pub event: T,
}

/// One recognised word. Times are on the session audio timeline (ms since the run's first
/// audio, persisting across reconnects).
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub punctuated: Option<String>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: f32,
}

/// What a provider reports.
#[derive(Debug, Clone, PartialEq)]
pub enum SttEvent {
    /// Interim text. `replayed` marks text recognised from the reconnect replay buffer; it must
    /// never auto-present (STT-29). (Extension over §4.3, which has the flag on `Final` only:
    /// detection runs on partials, so they need it too.)
    Partial {
        text: String,
        words: Vec<Word>,
        audio_start_ms: u64,
        audio_end_ms: u64,
        replayed: bool,
    },
    Final {
        text: String,
        words: Vec<Word>,
        confidence: f32,
        speech_final: bool,
        audio_start_ms: u64,
        audio_end_ms: u64,
        replayed: bool,
    },
    UtteranceEnd {
        last_word_end_ms: u64,
    },
    SpeechStarted {
        audio_ms: u64,
    },
    Status(SttStatus),
}

/// Connection status (STT-25, STT-28, STT-40).
#[derive(Debug, Clone, PartialEq)]
pub enum SttStatus {
    Connecting,
    /// Transcripts are flowing on the first connection of the run.
    Live,
    /// Waiting `next_in_ms` before reconnect attempt `attempt` (1-based).
    Reconnecting {
        attempt: u32,
        next_in_ms: u32,
    },
    /// From attempt 6 on: "Offline. Retrying every 10 s".
    Offline {
        retry_every_ms: u32,
    },
    /// Transcripts are flowing again after a drop.
    Recovered,
    /// Connected through the system proxy after the direct connection failed.
    ViaProxy,
    /// Terminal: the run ended and will not retry.
    Failed(SttFailure),
}

/// Closed list of failure reasons with operator text (§4.5).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SttFailure {
    #[error("Add a Deepgram API key in Settings")]
    NoApiKey,
    #[error("Deepgram rejected the API key")]
    KeyRejected,
    #[error("Deepgram account has no credit")]
    NoCredit,
    #[error("Deepgram rejected the settings: {0}")]
    BadRequest(String),
    #[error("No network: could not resolve api.deepgram.com")]
    DnsFailed,
    #[error("Could not reach Deepgram: the connection timed out")]
    ConnectTimeout,
    #[error("Secure connection failed (check proxy or certificate): {0}")]
    TlsFailed(String),
    #[error("Proxy failed: {0}")]
    ProxyFailed(String),
    #[error("Deepgram server error ({0})")]
    ServerError(u16),
    /// Connection refused/reset and similar socket errors. (Not in the §4.5 list, which has no
    /// slot for a plain network error that is neither DNS, timeout, TLS nor proxy.)
    #[error("Network error: {0}")]
    Network(String),
    #[error("No working microphone found")]
    NoInputDevice,
    #[error("Could not open {device}: {detail}")]
    DeviceOpenFailed { device: String, detail: String },
    #[error("Internal error: {0}")]
    Internal(String),
}

impl SttFailure {
    /// Whether a connect failing this way may be retried (STT-26, STT-27).
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::DnsFailed
                | Self::ConnectTimeout
                | Self::TlsFailed(_)
                | Self::ProxyFailed(_)
                | Self::ServerError(_)
                | Self::Network(_)
        )
    }

    /// Network-class failures after which a system proxy is tried (STT-31).
    pub fn is_network(&self) -> bool {
        matches!(
            self,
            Self::DnsFailed | Self::ConnectTimeout | Self::Network(_)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operator_text_and_retry_class() {
        assert_eq!(
            SttFailure::DnsFailed.to_string(),
            "No network: could not resolve api.deepgram.com"
        );
        assert_eq!(
            SttFailure::BadRequest("bad model".into()).to_string(),
            "Deepgram rejected the settings: bad model"
        );
        assert!(!SttFailure::KeyRejected.is_retryable());
        assert!(!SttFailure::NoCredit.is_retryable());
        assert!(!SttFailure::BadRequest(String::new()).is_retryable());
        assert!(SttFailure::ServerError(503).is_retryable());
        assert!(SttFailure::DnsFailed.is_network());
        assert!(!SttFailure::TlsFailed(String::new()).is_network());
    }
}
