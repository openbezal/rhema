//! The source spec: what each translation must contain (DATA-01, DATA-04, 06-data §4.2).
//!
//! v1 builds from the legacy DB, so the bundled spec (`specs/legacy-v0.3.json`) pins the
//! per-book verse counts of the released v0.3.x `data/rhema.db`. The `ebible_vpl` /
//! `scrollmapper_json` spec of §4.2 adds archive and entry hashes to the same per-translation
//! expectations.

use std::collections::HashSet;

use serde::Deserialize;

use crate::BuildError;

/// The spec bundled with the tool for `--from-legacy`.
pub const LEGACY_SPEC: &str = include_str!("../specs/legacy-v0.3.json");

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub version: u32,
    pub kind: String,
    #[serde(default)]
    pub note: Option<String>,
    /// In `sort_order`.
    pub translations: Vec<TranslationSpec>,
    #[serde(default)]
    pub cross_references: Option<CrossRefSpec>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationSpec {
    pub code: String,
    pub language: String,
    pub verses: u32,
    /// 66 entries, canonical order.
    pub book_verse_counts: Vec<u32>,
    /// `"book.chapter.verse"` rows whose text may be empty (omission placeholders).
    #[serde(default)]
    pub allowed_empty: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossRefSpec {
    pub file: String,
    pub source: String,
    pub sha256: String,
}

impl TranslationSpec {
    pub fn allowed_empty_set(&self) -> Result<HashSet<(i64, i64, i64)>, BuildError> {
        self.allowed_empty
            .iter()
            .map(|s| {
                let p: Vec<i64> = s.split('.').map(str::parse).collect::<Result<_, _>>().map_err(|_| self.bad(s))?;
                match p[..] {
                    [b, c, v] => Ok((b, c, v)),
                    _ => Err(self.bad(s)),
                }
            })
            .collect()
    }
    fn bad(&self, s: &str) -> BuildError {
        BuildError::Spec(format!("{}: allowed_empty entry {s:?} is not book.chapter.verse", self.code))
    }
}

impl Spec {
    pub fn parse(text: &str) -> Result<Self, BuildError> {
        let spec: Spec = serde_json::from_str(text).map_err(|e| BuildError::Spec(e.to_string()))?;
        if spec.version != 1 {
            return Err(BuildError::Spec(format!("spec version {} is not supported", spec.version)));
        }
        let mut seen = HashSet::new();
        for t in &spec.translations {
            if !seen.insert(t.code.to_ascii_uppercase()) {
                return Err(BuildError::Spec(format!("{} is listed twice", t.code)));
            }
            if t.book_verse_counts.len() != 66 {
                return Err(BuildError::Spec(format!("{}: book_verse_counts has {} entries, not 66", t.code, t.book_verse_counts.len())));
            }
            let sum: u32 = t.book_verse_counts.iter().sum();
            if sum != t.verses {
                return Err(BuildError::Spec(format!("{}: book_verse_counts sum to {sum}, verses says {}", t.code, t.verses)));
            }
            t.allowed_empty_set()?;
        }
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_legacy_spec_is_consistent() {
        let s = Spec::parse(LEGACY_SPEC).unwrap();
        let codes: Vec<_> = s.translations.iter().map(|t| t.code.as_str()).collect();
        assert_eq!(codes, ["AMP", "ESV", "KJV", "NASB", "NIV", "NKJV", "NLT", "OYCB", "BSRK", "BIUO"]);
        let bsrk = &s.translations[8];
        assert_eq!(bsrk.verses, 31087);
        assert!(s.cross_references.is_some());
    }

    #[test]
    fn inconsistent_specs_are_rejected() {
        let one = |counts: &str, verses: u32| {
            format!(r#"{{"version":1,"kind":"legacy_db","translations":[{{"code":"KJV","language":"en","verses":{verses},"book_verse_counts":{counts}}}]}}"#)
        };
        let ones = format!("[{}]", vec!["1"; 66].join(","));
        assert!(Spec::parse(&one(&ones, 66)).is_ok());
        assert!(Spec::parse(&one(&ones, 67)).is_err());
        assert!(Spec::parse(&one("[1,2]", 3)).is_err());
    }
}
