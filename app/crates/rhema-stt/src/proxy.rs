//! Proxy settings and the HTTP CONNECT tunnel (STT-31).

use std::fmt;

use base64::Engine;

use crate::event::SttFailure;

/// Settings → Network → Proxy.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum ProxyConfig {
    /// OS proxy settings (`HTTPS_PROXY` / `ALL_PROXY` honoured). Direct first; on a network
    /// failure, one attempt through the system proxy.
    #[default]
    System,
    /// Always connect directly.
    None,
    /// Always tunnel through this proxy. The password comes from the credential store.
    Manual(ProxyTarget),
}

impl fmt::Debug for ProxyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            Self::None => f.write_str("None"),
            Self::Manual(t) => write!(f, "Manual({t:?})"),
        }
    }
}

/// An HTTP proxy endpoint. `Debug` never shows the password.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxyTarget {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl fmt::Debug for ProxyTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "http://{}:{}", self.host, self.port)?;
        if self.username.is_some() {
            f.write_str(" (with credentials)")?;
        }
        Ok(())
    }
}

impl ProxyTarget {
    /// Parses `http://[user[:pass]@]host[:port]` (scheme optional, default port 8080). Only
    /// plain HTTP proxies are supported; the tunnelled traffic is still TLS.
    pub fn parse(url: &str) -> Option<Self> {
        let url = url.trim();
        let rest = match url.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => rest,
            Some(_) => return None,
            None => url,
        };
        let rest = rest.trim_end_matches('/');
        let (auth, hostport) = match rest.rsplit_once('@') {
            Some((a, h)) => (Some(a), h),
            None => (None, rest),
        };
        // `[v6]:port`, `host:port` or a bare host.
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) if !p.contains(']') => (h, p.parse().ok()?),
            _ => (hostport, 8080),
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if host.is_empty() || host.contains('/') {
            return None;
        }
        let (username, password) = match auth {
            Some(a) => match a.split_once(':') {
                Some((u, p)) => (Some(percent_decode(u)), Some(percent_decode(p))),
                None => (Some(percent_decode(a)), None),
            },
            None => (None, None),
        };
        Some(Self {
            host: host.to_owned(),
            port,
            username,
            password,
        })
    }

    /// The CONNECT request for `host:port`.
    pub fn connect_request(&self, host: &str, port: u16) -> String {
        let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
        if let Some(user) = &self.username {
            let creds = format!("{user}:{}", self.password.as_deref().unwrap_or(""));
            let b64 = base64::engine::general_purpose::STANDARD.encode(creds);
            req.push_str(&format!("Proxy-Authorization: Basic {b64}\r\n"));
        }
        req.push_str("\r\n");
        req
    }
}

/// The system proxy from the environment for `host`, honouring `NO_PROXY` (STT-31). `get` reads
/// an environment variable. (Native OS proxy settings and PAC are not read yet; see report.)
pub fn system_proxy_from_env(
    get: impl Fn(&str) -> Option<String>,
    host: &str,
) -> Option<ProxyTarget> {
    let no_proxy = get("NO_PROXY")
        .or_else(|| get("no_proxy"))
        .unwrap_or_default();
    let host_l = host.to_ascii_lowercase();
    for entry in no_proxy.split(',').map(|e| e.trim().to_ascii_lowercase()) {
        if entry.is_empty() {
            continue;
        }
        if entry == "*" {
            return None;
        }
        let suffix = entry.trim_start_matches('.');
        if host_l == suffix || host_l.ends_with(&format!(".{suffix}")) {
            return None;
        }
    }
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
        .iter()
        .filter_map(|k| get(k))
        .find(|v| !v.trim().is_empty())
        .and_then(|v| ProxyTarget::parse(&v))
}

/// Maximum size of a CONNECT response header.
pub const MAX_CONNECT_RESPONSE: usize = 8 * 1024;

/// Checks a CONNECT response header (everything up to and including the blank line).
pub fn check_connect_response(head: &[u8]) -> Result<(), SttFailure> {
    let text = String::from_utf8_lossy(head);
    let status_line = text.lines().next().unwrap_or("").trim();
    let mut parts = status_line.split_whitespace();
    let proto = parts.next().unwrap_or("");
    let code: Option<u16> = parts.next().and_then(|c| c.parse().ok());
    if !proto.starts_with("HTTP/") {
        return Err(SttFailure::ProxyFailed(format!(
            "unexpected reply: {}",
            truncate(status_line, 80)
        )));
    }
    match code {
        Some(200..=299) => Ok(()),
        Some(407) => Err(SttFailure::ProxyFailed(
            "proxy authentication required".into(),
        )),
        Some(c) => Err(SttFailure::ProxyFailed(format!(
            "proxy refused the tunnel ({c})"
        ))),
        None => Err(SttFailure::ProxyFailed(format!(
            "unexpected reply: {}",
            truncate(status_line, 80)
        ))),
    }
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proxy_urls() {
        let p = ProxyTarget::parse("http://proxy.church.local:3128").unwrap();
        assert_eq!(
            (p.host.as_str(), p.port, p.username.as_deref()),
            ("proxy.church.local", 3128, None)
        );
        let p = ProxyTarget::parse("http://media%40church:p%3Ass@10.0.0.2:8080/").unwrap();
        assert_eq!(p.username.as_deref(), Some("media@church"));
        assert_eq!(p.password.as_deref(), Some("p:ss"));
        assert_eq!(ProxyTarget::parse("10.0.0.2").unwrap().port, 8080);
        assert!(ProxyTarget::parse("socks5://x:1080").is_none());
        assert!(ProxyTarget::parse("http://:80").is_none());
    }

    #[test]
    fn debug_never_shows_password() {
        let p = ProxyTarget::parse("http://u:hunter2@h:1").unwrap();
        let s = format!("{:?}", ProxyConfig::Manual(p));
        assert!(!s.contains("hunter2"), "{s}");
        assert!(s.contains("with credentials"));
    }

    #[test]
    fn connect_request_with_basic_auth() {
        let p = ProxyTarget::parse("http://user:pass@h:1").unwrap();
        let req = p.connect_request("api.deepgram.com", 443);
        assert!(req.starts_with(
            "CONNECT api.deepgram.com:443 HTTP/1.1\r\nHost: api.deepgram.com:443\r\n"
        ));
        assert!(req.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n"));
        assert!(req.ends_with("\r\n\r\n"));
    }

    #[test]
    fn env_proxy_and_no_proxy() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        let p = system_proxy_from_env(env(&[("HTTPS_PROXY", "http://p:3128")]), "api.deepgram.com")
            .unwrap();
        assert_eq!(p.port, 3128);
        let p =
            system_proxy_from_env(env(&[("all_proxy", "http://q:1")]), "api.deepgram.com").unwrap();
        assert_eq!(p.host, "q");
        assert!(
            system_proxy_from_env(
                env(&[
                    ("HTTPS_PROXY", "http://p:3128"),
                    ("NO_PROXY", ".deepgram.com")
                ]),
                "api.deepgram.com"
            )
            .is_none()
        );
        assert!(
            system_proxy_from_env(
                env(&[("HTTPS_PROXY", "http://p:3128"), ("no_proxy", "*")]),
                "x"
            )
            .is_none()
        );
        assert!(system_proxy_from_env(env(&[]), "api.deepgram.com").is_none());
    }

    #[test]
    fn connect_responses() {
        assert!(check_connect_response(b"HTTP/1.1 200 Connection established\r\n\r\n").is_ok());
        assert_eq!(
            check_connect_response(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"),
            Err(SttFailure::ProxyFailed(
                "proxy authentication required".into()
            ))
        );
        assert!(matches!(
            check_connect_response(b"HTTP/1.0 403 Forbidden\r\n\r\n"),
            Err(SttFailure::ProxyFailed(_))
        ));
        assert!(matches!(
            check_connect_response(b"SSH-2.0-OpenSSH\r\n"),
            Err(SttFailure::ProxyFailed(_))
        ));
    }
}
