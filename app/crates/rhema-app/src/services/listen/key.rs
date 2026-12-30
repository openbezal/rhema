//! Where the Deepgram key comes from. Only the environment for now; the Settings screen will add
//! the system's password store behind the same type. A key is never logged or printed.

use std::sync::Arc;

use rhema_stt::ApiKey;

/// Asked each time listening starts, so a key added later is picked up.
pub type KeySource = Arc<dyn Fn() -> Option<ApiKey> + Send + Sync>;

pub fn from_environment() -> KeySource {
    Arc::new(|| std::env::var("DEEPGRAM_API_KEY").ok().and_then(ApiKey::new))
}
