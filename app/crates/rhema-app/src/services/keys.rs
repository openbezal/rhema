//! Secrets in the operating system's credential store (STT-33, CTL §3). Every call blocks and may
//! make the system ask the operator, so none runs on the UI thread. Secrets are never logged.

use rune::credentials::{CredentialError, Credentials};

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
