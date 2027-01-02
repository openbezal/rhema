//! The Deepgram API key. It never appears in the URL, logs, `Debug` output or error text
//! (STT-20, STT-33).

use std::fmt;

/// A secret API key. `Debug` is redacted and there is no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Wraps a key; surrounding whitespace is trimmed. Returns `None` for an empty key.
    pub fn new(key: impl Into<String>) -> Option<Self> {
        let k = key.into().trim().to_owned();
        (!k.is_empty()).then_some(Self(k))
    }

    /// The `Authorization` header value.
    pub(crate) fn header_value(&self) -> String {
        format!("Token {}", self.0)
    }

    /// "set" / "missing", the only thing logs may say about a key (STT-34).
    pub fn describe(key: Option<&ApiKey>) -> &'static str {
        if key.is_some() { "set" } else { "missing" }
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_printed() {
        let k = ApiKey::new("  dg-secret-123 ").unwrap();
        assert_eq!(format!("{k:?}"), "ApiKey(<redacted>)");
        assert!(!format!("{:?}", Some(k.clone())).contains("secret"));
        assert_eq!(k.header_value(), "Token dg-secret-123");
        assert!(ApiKey::new("   ").is_none());
        assert_eq!(ApiKey::describe(Some(&k)), "set");
        assert_eq!(ApiKey::describe(None), "missing");
    }
}
