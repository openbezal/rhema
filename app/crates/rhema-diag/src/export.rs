//! Diagnostics export (ARCH-28, REL-60–62).
//!
//! Builds one UTF-8 text document: the privacy notice as the first line, a header, JSON sections the
//! app supplies (status snapshot, frame stats per output, service states and restart counts, output
//! config, devices …), then log records from the last N minutes. Every byte after the notice goes
//! through [`Redactor`], so credentials never leave the machine even if one slipped into a log.
//!
//! This crate only produces the text; the app writes it with `rhema-store`'s atomic writer to the
//! path from the native save dialog (keeps the crate graph as ARCH §2 draws it).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::init::LOG_STEM;
use crate::rotate::archives;
use crate::stamp::{epoch_ms, log_stamp, parse_log_stamp};

/// REL-61: shown before saving and written as the first line of the file.
pub const PRIVACY_NOTICE: &str = "This file contains short fragments of speech picked up by transcription, device names and settings. It does not contain your API keys.";

/// Default log window (REL-60).
pub const DEFAULT_WINDOW: Duration = Duration::from_secs(120 * 60);

const REDACTED: &str = "[redacted]";

/// What the app hands over for a bundle.
#[derive(Clone, Debug, Default)]
pub struct DiagnosticsInput {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub gpu: Option<String>,
    /// Named JSON sections, written in order (e.g. `status`, `frame_stats`, `services`).
    pub sections: Vec<(String, Value)>,
    /// Exact secret values to scrub wherever they appear (Deepgram key, remote token, proxy password).
    pub secrets: Vec<String>,
}

/// Removes credentials from text and JSON.
#[derive(Clone, Debug, Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

/// JSON keys whose values are always replaced (compared lowercase with `_`/`-` removed).
const SECRET_KEY_PARTS: &[&str] = &[
    "apikey",
    "token",
    "secret",
    "password",
    "passwd",
    "authorization",
    "credential",
    "bearer",
];

/// Words that name a credential in text. The value after `key: value`, `key=value`,
/// `"key": "value"` or `key: Some("value")` is replaced.
const TEXT_KEYS: &[&str] = &[
    "token", "apikey", "api_key", "api-key", "password", "passwd", "secret",
];

/// `Authorization` schemes: the credential is the word after the scheme.
const AUTH_SCHEMES: &[&str] = &["bearer", "token", "basic", "digest"];

impl Redactor {
    pub fn new(secrets: &[String]) -> Self {
        // Very short values would scrub ordinary words; credentials are long.
        let mut secrets: Vec<String> = secrets.iter().filter(|s| s.len() >= 6).cloned().collect();
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self { secrets }
    }

    pub fn text(&self, input: &str) -> String {
        let mut out = input.to_owned();
        for s in &self.secrets {
            out = out.replace(s.as_str(), REDACTED);
        }
        redact_credentials(&redact_url_userinfo(&out))
    }

    pub fn json(&self, v: &Value) -> Value {
        match v {
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, val)| {
                        let norm: String = k
                            .to_ascii_lowercase()
                            .chars()
                            .filter(|c| *c != '_' && *c != '-')
                            .collect();
                        let secret =
                            SECRET_KEY_PARTS.iter().any(|p| norm.contains(p)) && !val.is_null();
                        (
                            k.clone(),
                            if secret {
                                Value::String(REDACTED.into())
                            } else {
                                self.json(val)
                            },
                        )
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.json(x)).collect()),
            Value::String(s) => Value::String(self.text(s)),
            other => other.clone(),
        }
    }
}

fn is_value_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '&' | ',' | ';' | ')' | ']' | '}' | '\\')
}

/// Skips any of `chars` at `at`, returning the new offset.
fn skip(s: &str, mut at: usize, chars: &[char]) -> usize {
    while let Some(c) = s.get(at..).and_then(|r| r.chars().next())
        && chars.contains(&c)
    {
        at += c.len_utf8();
    }
    at
}

/// The byte range of a value starting at `at`: up to the closing quote when it is quoted,
/// otherwise up to the next delimiter. `None` when there is nothing to hide.
fn value_at(s: &str, at: usize) -> Option<(usize, usize)> {
    let at = skip(s, at, &['\\']);
    let rest = s.get(at..)?;
    let (start, len) = match rest.chars().next()? {
        q @ ('"' | '\'') => (
            at + 1,
            rest.get(1..)?
                .find([q, '\\', '\n'])
                .unwrap_or(rest.len() - 1),
        ),
        _ => (at, rest.find(is_value_end).unwrap_or(rest.len())),
    };
    let already = s.get(start..)?.starts_with(REDACTED);
    (len > 0 && !already).then_some((start, start + len))
}

/// After a key name ending at `at`: `[quote] [space] (:|=) [space] [Some(]` and then the value.
fn keyed_value(s: &str, lower: &str, at: usize) -> Option<(usize, usize)> {
    let at = skip(s, at, &['\\', '"', '\'']);
    let at = skip(s, at, &[' ', '\t']);
    if !matches!(s.get(at..)?.chars().next()?, ':' | '=') {
        return None;
    }
    let mut at = skip(s, at + 1, &[' ', '\t']);
    if lower.get(at..)?.starts_with("some(") {
        at += "some(".len();
    }
    value_at(s, at)
}

/// Replaces credentials that follow a telltale word (`Authorization: Token …`, `token=…`,
/// `password: "…"`, `Bearer …`).
fn redact_credentials(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let (mut copied, mut i) = (0, 0);
    while i < s.len() {
        let Some(rest) = lower.get(i..) else {
            // Not a character boundary.
            i += 1;
            continue;
        };
        let (key_len, span) = if rest.starts_with("authorization") {
            let end = i + "authorization".len();
            let span = keyed_value(s, &lower, end).map(|(start, word_end)| {
                // `Token <key>`: the scheme alone is not the secret, the next word is.
                let scheme = lower.get(start..word_end).unwrap_or_default();
                let next = AUTH_SCHEMES
                    .contains(&scheme)
                    .then(|| s.get(word_end..)?.strip_prefix(' ').map(|_| word_end + 1))
                    .flatten()
                    .and_then(|at| {
                        s.get(at..)?
                            .find(is_value_end)
                            .or(Some(s.len() - at))
                            .map(|n| at + n)
                    });
                (
                    start,
                    next.filter(|e| *e > word_end + 1).unwrap_or(word_end),
                )
            });
            (end - i, span)
        } else if rest.starts_with("bearer ") {
            let end = i + "bearer".len();
            (end - i, value_at(s, skip(s, end, &[' '])))
        } else if let Some(k) = TEXT_KEYS.iter().find(|k| rest.starts_with(**k)) {
            (k.len(), keyed_value(s, &lower, i + k.len()))
        } else {
            i += 1;
            continue;
        };
        match span {
            Some((start, end)) => {
                out.push_str(s.get(copied..start).unwrap_or_default());
                out.push_str(REDACTED);
                copied = end;
                i = end;
            }
            None => i += key_len,
        }
    }
    out.push_str(s.get(copied..).unwrap_or_default());
    out
}

/// Replaces the password (or a lone user-info token) in `scheme://user:password@host` URLs.
fn redact_url_userinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(i) = s.get(from..).and_then(|r| r.find("://")) {
        let start = from + i + 3;
        let rest = s.get(start..).unwrap_or_default();
        let len = rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | '<' | '>')
            })
            .unwrap_or(rest.len());
        let authority = rest.get(..len).unwrap_or_default();
        if let Some(at) = authority.rfind('@') {
            let userinfo = authority.get(..at).unwrap_or_default();
            let secret_from = userinfo.find(':').map_or(0, |c| c + 1);
            if at > secret_from {
                out.push_str(s.get(copied..start + secret_from).unwrap_or_default());
                out.push_str(REDACTED);
                copied = start + at;
            }
        }
        from = start + len;
    }
    out.push_str(s.get(copied..).unwrap_or_default());
    out
}

/// Log files in `dir`, oldest archive first and the live `rhema.log` last.
pub fn log_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = archives(dir, LOG_STEM)?;
    let live = dir.join(format!("{LOG_STEM}.log"));
    if live.is_file() {
        files.push(live);
    }
    Ok(files)
}

/// Keeps records stamped at or after `cutoff_ms`; continuation lines follow their record, and
/// orphan continuation lines before the first kept record are dropped.
pub fn filter_since(contents: &str, cutoff_ms: Option<i64>) -> Vec<&str> {
    let Some(cut) = cutoff_ms else {
        return contents.lines().collect();
    };
    let mut keep = false;
    contents
        .lines()
        .filter(|l| {
            if let Some(t) = parse_log_stamp(l) {
                keep = t >= cut;
            }
            keep
        })
        .collect()
}

/// Reads log records from the last `window` (all records when `None`). Unreadable bytes are
/// replaced rather than failing the export.
pub fn collect_logs(dir: &Path, window: Option<Duration>, now: SystemTime) -> io::Result<String> {
    let cutoff = window.map(|w| epoch_ms(now) - i64::try_from(w.as_millis()).unwrap_or(i64::MAX));
    let mut out = String::new();
    for f in log_files(dir)? {
        let bytes = fs::read(&f)?;
        let text = String::from_utf8_lossy(&bytes);
        for l in filter_since(&text, cutoff) {
            out.push_str(l);
            out.push('\n');
        }
    }
    Ok(out)
}

/// The whole diagnostics document.
pub fn build_bundle(input: &DiagnosticsInput, logs: &str, now: SystemTime) -> String {
    let r = Redactor::new(&input.secrets);
    let mut body = String::new();
    body.push_str(&format!(
        "Rhema diagnostics — exported {} UTC\n",
        log_stamp(now)
    ));
    body.push_str(&format!(
        "Version: {}\nPlatform: {} {}\n",
        input.app_version, input.os, input.arch
    ));
    body.push_str(&format!(
        "GPU: {}\n",
        input.gpu.as_deref().unwrap_or("unknown")
    ));
    body.push_str("Times in logs are UTC.\n");
    for (name, value) in &input.sections {
        let pretty = serde_json::to_string_pretty(&r.json(value)).unwrap_or_else(|_| "null".into());
        body.push_str(&format!("\n== {name} ==\n{pretty}\n"));
    }
    body.push_str("\n== log ==\n");
    body.push_str(logs);
    format!("{PRIVACY_NOTICE}\n{}", r.text(&body))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::stamp::from_epoch_ms;

    const T1: &str = "[2026-08-19][10:00:00.000][rhema][INFO] one";
    const T2: &str = "[2026-08-19][10:30:00.000][rhema][INFO] two";
    const T3: &str = "[2026-08-19][11:00:00.000][rhema][INFO] three";

    #[test]
    fn filter_keeps_window_and_continuations() {
        let log = format!("orphan\n{T1}\n{T2}\n  at frame 1\n{T3}\n");
        let cut = parse_log_stamp(T2);
        assert_eq!(filter_since(&log, cut), vec![T2, "  at frame 1", T3]);
        assert_eq!(filter_since(&log, None).len(), 5);
        assert!(filter_since(&log, Some(i64::MAX)).is_empty());
    }

    #[test]
    fn archives_come_before_the_live_log() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rhema.log"), format!("{T3}\n")).unwrap();
        fs::write(
            dir.path().join("rhema_2026-08-19_10-00-00.log"),
            format!("{T1}\n"),
        )
        .unwrap();
        fs::write(
            dir.path().join("rhema_2026-08-19_10-30-00.log"),
            format!("{T2}\n"),
        )
        .unwrap();
        fs::write(dir.path().join("other.log"), "nope\n").unwrap();
        let now = from_epoch_ms(parse_log_stamp(T3).unwrap());
        let all = collect_logs(dir.path(), None, now).unwrap();
        assert_eq!(all, format!("{T1}\n{T2}\n{T3}\n"));
        let recent = collect_logs(dir.path(), Some(Duration::from_secs(45 * 60)), now).unwrap();
        assert_eq!(recent, format!("{T2}\n{T3}\n"));
    }

    #[test]
    fn bundle_starts_with_notice_and_has_no_secrets() {
        let secret = "dg-SECRET-0123456789".to_owned();
        let token = "tok_abcdefghijklmnop".to_owned();
        let input = DiagnosticsInput {
            app_version: "1.0.0".into(),
            os: "macos".into(),
            arch: "aarch64".into(),
            gpu: Some("Apple M2".into()),
            sections: vec![
                ("status".into(), json!({"on_air": true, "live_verse": null})),
                (
                    "settings".into(),
                    json!({"deepgramApiKey": secret, "remote": {"token": token, "port": 8080}, "custom_keyterms": ["grace"]}),
                ),
                ("frame_stats".into(), json!([{"id": "main", "sent": 10}])),
                (
                    "services".into(),
                    json!({"stt": {"state": "running", "restarts": 1}}),
                ),
            ],
            secrets: vec![secret.clone(), token.clone()],
        };
        let logs = format!(
            "{T1} connecting with key {secret}\n{T2} GET /api/v1/status?token=leaked123 Authorization: Bearer otherleak\n{T3} \"apiKey\":\"zzz-unlisted\"\n"
        );
        let out = build_bundle(&input, &logs, from_epoch_ms(0));
        assert_eq!(out.lines().next(), Some(PRIVACY_NOTICE));
        for bad in [
            secret.as_str(),
            token.as_str(),
            "leaked123",
            "otherleak",
            "zzz-unlisted",
        ] {
            assert!(!out.contains(bad), "{bad} leaked:\n{out}");
        }
        assert!(out.contains("\"on_air\": true"));
        assert!(out.contains("\"sent\": 10"));
        assert!(out.contains("\"restarts\": 1"));
        assert!(out.contains("grace"), "non-secret keys survive");
        assert!(out.contains("== log =="));
    }

    #[test]
    fn marker_redaction_is_idempotent_and_unicode_safe() {
        let r = Redactor::new(&[]);
        let once = r.text("token=abc é token=[redacted]");
        assert_eq!(once, "token=[redacted] é token=[redacted]");
        assert_eq!(r.text(&once), once);
    }

    #[test]
    fn unlisted_credentials_are_scrubbed_in_every_shape_they_get_logged_in() {
        let r = Redactor::new(&[]);
        for line in [
            // Deepgram's scheme is `Token <key>`, a proxy's is `Basic <base64>`.
            "GET /v1/listen Authorization: Token LEAKED-KEY-1 Host: api.deepgram.com",
            "headers: {\"authorization\": \"Token LEAKED-KEY-1\"}",
            "Proxy-Authorization: Basic LEAKED-KEY-1",
            // `{:?}` of a config struct, and pretty JSON.
            "HttpConfig { port: 8080, token: Some(\"LEAKED-KEY-1\"), workers: 4 }",
            "ProxyConfig { password: \"LEAKED-KEY-1\" }",
            "{ \"token\": \"LEAKED-KEY-1\" }",
            "api_key: LEAKED-KEY-1",
            "apiKey = 'LEAKED-KEY-1'",
            "secret=LEAKED-KEY-1",
            // Credentials inside a URL.
            "connecting through http://alice:LEAKED-KEY-1@proxy.example:3128/",
        ] {
            let out = r.text(line);
            assert!(!out.contains("LEAKED-KEY-1"), "leaked: {out}");
            assert_eq!(r.text(&out), out, "not idempotent: {line}");
        }
        // Ordinary text around the markers survives.
        assert_eq!(
            r.text("remote token rotated; 3 tokens kept, see https://example.com/a:b@c"),
            "remote token rotated; 3 tokens kept, see https://example.com/a:b@c"
        );
        let out = r.text("Authorization: Token abc Host: api.deepgram.com");
        assert!(out.ends_with("Host: api.deepgram.com"), "{out}");
    }
}
