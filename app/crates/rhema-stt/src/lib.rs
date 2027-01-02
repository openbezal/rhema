//! Speech-to-text provider trait and the Deepgram streaming client (`05-transcription-audio.md` §1.2–1.3).
//!
//! The provider consumes 20 ms frames from `rhema-audio`, streams them to Deepgram nova-3 in
//! 100 ms chunks and emits typed [`SttEvent`]s, each [`Tagged`] with the session revision and
//! the [`RunId`] that produced it. Consumers drop anything whose tag is not current.

pub mod backoff;
pub mod deepgram;
pub mod event;
pub mod fake;
pub mod key;
pub mod message;
pub mod net;
pub mod provider;
pub mod proxy;
pub mod timeline;
pub mod transport;

pub use deepgram::{DeepgramProvider, DeepgramTimings, listen_url};
pub use event::{SttEvent, SttFailure, SttStatus, Tagged, Word};
pub use fake::{FakeProvider, ScriptStep};
pub use key::ApiKey;
pub use provider::{
    AudioRx, RunHandle, RunId, RunToken, StopOutcome, SttProvider, SttRunConfig, SttStartError,
    SttTx,
};
pub use proxy::{ProxyConfig, ProxyTarget};

/// Boxed `Send` future, so provider and transport traits stay object-safe.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;
