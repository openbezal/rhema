//! Where the Deepgram key comes from. The environment first, then the system's password store,
//! where the import from the old app (and later the Settings screen) puts it. A key is never logged
//! or printed.

use std::sync::Arc;

use rhema_stt::ApiKey;
use rune::credentials::Credentials;

use crate::services::keys;

/// Asked each time listening starts, so a key added later is picked up. Called on the listening
/// thread, because the system may stop to ask the operator.
pub type KeySource = Arc<dyn Fn() -> Option<ApiKey> + Send + Sync>;

pub fn from_environment() -> KeySource {
    Arc::new(|| std::env::var("DEEPGRAM_API_KEY").ok().and_then(ApiKey::new))
}

pub fn from_environment_or(store: Credentials) -> KeySource {
    let environment = from_environment();
    Arc::new(move || {
        environment().or_else(|| match keys::read(&store, keys::DEEPGRAM_KEY) {
            Ok(k) => k.and_then(ApiKey::new),
            Err(e) => {
                tracing::warn!(target: "rhema::listen", "cannot read the saved key: {e}");
                None
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imported_key_is_used_for_listening() {
        let store = Credentials::memory();
        let stored = || keys::read(&store, keys::DEEPGRAM_KEY).unwrap();
        assert!(stored().is_none());
        keys::write(&store, keys::DEEPGRAM_KEY, "imported").unwrap();
        assert!(from_environment_or(store.clone())().is_some());
    }
}
