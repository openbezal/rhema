//! Where the Deepgram key comes from: [`KeyStore`], where Settings and the import from the old app
//! put it, with the environment ahead of it. A key is never logged or printed.

use std::sync::Arc;

use rhema_stt::ApiKey;

use crate::services::keys::KeyStore;

/// Asked each time listening starts, so a key added later is picked up. Called on the listening
/// thread, because the system may stop to ask the operator.
pub type KeySource = Arc<dyn Fn() -> Option<ApiKey> + Send + Sync>;

pub fn from_environment() -> KeySource {
    Arc::new(|| std::env::var("DEEPGRAM_API_KEY").ok().and_then(ApiKey::new))
}

pub fn from(keys: KeyStore) -> KeySource {
    Arc::new(move || keys.deepgram())
}
