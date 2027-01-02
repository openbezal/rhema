//! Token handling (CTL §3 "Binding and security").

use std::net::IpAddr;

/// A fresh token: 32 random bytes, base64url without padding (43 characters).
pub fn generate_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(base64url(&bytes))
}

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let chars = chunk.len() + 1;
        for i in 0..chars {
            let idx = (n >> (18 - 6 * i)) & 0x3f;
            out.push(char::from(ALPHABET[idx as usize]));
        }
    }
    out
}

/// Equality whose running time does not depend on where the inputs differ.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = u8::from(a.len() != b.len());
    let len = a.len().max(b.len());
    for i in 0..len {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

/// Whether a token is required: always on a non-loopback bind; on loopback only when one is set.
pub fn token_required(bind: IpAddr, token: Option<&str>) -> bool {
    !bind.is_loopback() || token.is_some_and(|t| !t.is_empty())
}

/// The token a request presents: `Authorization: Bearer <t>`, `X-Rhema-Token: <t>` or `?token=<t>`.
pub fn presented_token<'a>(
    headers: impl Iterator<Item = (&'a str, &'a str)>,
    query: Option<&str>,
) -> Option<String> {
    let mut found = None;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("authorization") {
            let v = value.trim();
            if let Some((scheme, rest)) = v.split_once(' ')
                && scheme.eq_ignore_ascii_case("bearer")
            {
                found = Some(rest.trim().to_owned());
            }
        } else if name.eq_ignore_ascii_case("x-rhema-token") {
            found = Some(value.trim().to_owned());
        }
    }
    found.or_else(|| {
        query?.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == "token").then(|| percent_decode(v))
        })
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            b.get(i),
            b.get(i + 1).copied().and_then(hex),
            b.get(i + 2).copied().and_then(hex),
        ) {
            (Some(b'%'), Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
            }
            (Some(b'+'), _, _) => {
                out.push(b' ');
                i += 1;
            }
            (Some(c), _, _) => {
                out.push(*c);
                i += 1;
            }
            (None, _, _) => break,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    #[test]
    fn tokens_are_43_url_safe_chars_and_differ() {
        let a = generate_token().unwrap();
        let b = generate_token().unwrap();
        assert_eq!(a.len(), 43);
        assert!(
            a.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        );
        assert_ne!(a, b);
        assert_eq!(base64url(b"hi?"), "aGk_");
        assert_eq!(base64url(b"\xfb\xff"), "-_8");
    }

    #[test]
    fn policy() {
        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        assert!(!token_required(lo, None));
        assert!(!token_required(lo, Some("")));
        assert!(token_required(lo, Some("t")));
        assert!(token_required(IpAddr::V4(Ipv4Addr::UNSPECIFIED), None));
        assert!(token_required(IpAddr::V6(Ipv6Addr::UNSPECIFIED), Some("t")));
        assert!(!token_required(IpAddr::V6(Ipv6Addr::LOCALHOST), None));
    }

    #[test]
    fn token_sources() {
        let h = [("Authorization", "Bearer abc")];
        assert_eq!(
            presented_token(h.iter().copied(), None).as_deref(),
            Some("abc")
        );
        let h = [("x-rhema-token", " xyz ")];
        assert_eq!(
            presented_token(h.iter().copied(), None).as_deref(),
            Some("xyz")
        );
        assert_eq!(
            presented_token(std::iter::empty(), Some("a=1&token=q%2Dw")).as_deref(),
            Some("q-w")
        );
        assert_eq!(presented_token(std::iter::empty(), Some("a=1")), None);
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"samf"));
        assert!(!constant_time_eq(b"same", b"same!"));
    }
}
