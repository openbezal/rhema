//! Secrets in the operating system's credential store (STT-33, CTL §3). Every call blocks and may
//! make the system ask the operator, so none runs on the UI thread. Secrets are never logged.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use rhema_stt::ApiKey;
use rhema_ui::data::{DataEvent, Secret};
use rhema_ui::settings::{KeyRequest, KeyState};
use rune::credentials::{CredentialError, Credentials};

use super::Emit;

pub const SERVICE: &str = "com.openbezal.rhema";
pub const DEEPGRAM_KEY: &str = "deepgram-api-key";
pub const REMOTE_TOKEN: &str = "remote-token";

pub fn read(store: &Credentials, account: &str) -> Result<Option<String>, CredentialError> {
    let found = store.read_account(SERVICE, account)?;
    Ok(found.and_then(|c| String::from_utf8(c.secret().to_vec()).ok()))
}

pub fn write(store: &Credentials, account: &str, secret: &str) -> Result<(), CredentialError> {
    store.write_account(SERVICE, account, secret.as_bytes())
}

/// Where the Deepgram key is looked for: the environment, then a key the credential store refused
/// (held until Rhema closes), then the store. Clones share all three.
#[derive(Clone)]
pub struct KeyStore {
    pub store: Credentials,
    environment: fn() -> Option<String>,
    session: Arc<Mutex<Option<Secret>>>,
}

impl KeyStore {
    pub fn new(store: Credentials) -> Self {
        Self::with_environment(store, || std::env::var("DEEPGRAM_API_KEY").ok())
    }

    pub fn with_environment(store: Credentials, environment: fn() -> Option<String>) -> Self {
        Self {
            store,
            environment,
            session: Arc::default(),
        }
    }

    pub fn environment(&self) -> Option<ApiKey> {
        (self.environment)().and_then(ApiKey::new)
    }

    /// The key that was refused by the store, if it is still in use.
    pub fn session(&self) -> Option<Secret> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn hold(&self, key: Option<Secret>) {
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = key;
    }

    /// The key to listen with.
    pub fn deepgram(&self) -> Option<ApiKey> {
        self.environment()
            .or_else(|| self.session()?.expose(|k| ApiKey::new(k)))
            .or_else(|| match read(&self.store, DEEPGRAM_KEY) {
                Ok(k) => k.and_then(ApiKey::new),
                Err(e) => {
                    tracing::warn!(target: "rhema::listen", "cannot read the saved key: {e}");
                    None
                }
            })
    }

    fn state(&self) -> KeyState {
        if self.environment().is_some() {
            return KeyState::FromEnvironment;
        }
        if self.session().is_some() {
            return KeyState::ThisTimeOnly;
        }
        match read(&self.store, DEEPGRAM_KEY) {
            Ok(Some(k)) if !k.trim().is_empty() => KeyState::Saved,
            Ok(_) => KeyState::Missing,
            Err(e) => {
                tracing::warn!(target: "rhema::keys", "the password store could not be read: {e}");
                KeyState::Unreadable
            }
        }
    }

    fn save(&self, key: Secret) {
        match key.expose(|k| write(&self.store, DEEPGRAM_KEY, k.trim())) {
            Ok(()) => self.hold(None),
            Err(e) => {
                tracing::warn!(target: "rhema::keys", "the password store refused the key: {e}");
                self.hold(Some(key));
            }
        }
    }

    fn remove(&self) -> Result<(), CredentialError> {
        self.hold(None);
        self.store.delete_account(SERVICE, DEEPGRAM_KEY).map(drop)
    }
}

/// The thread that looks up, saves and removes the key for Settings.
pub struct Keyring {
    tx: Sender<KeyRequest>,
}

impl Keyring {
    /// `changed` runs after the key was saved or removed, so listening looks again.
    pub fn start(
        keys: KeyStore,
        emit: Emit,
        changed: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().name("keyring".into()).spawn(move || {
            let mut last = None;
            while let Ok(req) = rx.recv() {
                let look_only = matches!(req, KeyRequest::Look);
                match req {
                    KeyRequest::Look | KeyRequest::Check => {}
                    KeyRequest::Save(key) => keys.save(key),
                    KeyRequest::Remove => {
                        if let Err(e) = keys.remove() {
                            tracing::warn!(target: "rhema::keys", "the key was not removed: {e}");
                            emit(DataEvent::Message("The key could not be removed from the password store.".into()));
                        }
                    }
                }
                let state = Some(keys.state());
                emit(DataEvent::Key(state.clone().unwrap_or_default()));
                // An import may have moved a key in without passing here.
                if !look_only || last != state {
                    changed();
                }
                last = state;
            }
        })?;
        Ok(Self { tx })
    }

    pub fn ask(&self, r: KeyRequest) {
        let _ = self.tx.send(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_wins_and_a_removed_key_is_gone() {
        let k = KeyStore::with_environment(Credentials::memory(), || None);
        assert_eq!(
            (k.state(), k.deepgram().is_some()),
            (KeyState::Missing, false)
        );
        k.save(Secret::new(" saved "));
        assert_eq!(
            (k.state(), k.deepgram()),
            (KeyState::Saved, ApiKey::new("saved"))
        );
        let env = KeyStore {
            environment: || Some("outside".into()),
            ..k.clone()
        };
        assert_eq!(
            (env.state(), env.deepgram()),
            (KeyState::FromEnvironment, ApiKey::new("outside"))
        );
        k.remove().unwrap();
        assert_eq!((k.state(), k.deepgram()), (KeyState::Missing, None));
    }

    #[test]
    fn a_key_the_store_refuses_lasts_until_the_app_closes() {
        let k = KeyStore::with_environment(Credentials::memory(), || None);
        k.hold(Some(Secret::new("held")));
        assert_eq!(
            (k.state(), k.deepgram()),
            (KeyState::ThisTimeOnly, ApiKey::new("held"))
        );
        assert_eq!(read(&k.store, DEEPGRAM_KEY).unwrap(), None);
        k.save(Secret::new("kept"));
        assert_eq!(
            (k.state(), k.deepgram()),
            (KeyState::Saved, ApiKey::new("kept"))
        );
    }
}
