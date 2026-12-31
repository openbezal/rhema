//! The source spec: what each translation must contain (DATA-01, DATA-04, 06-data §4.2).
//!
//! The bundled one (`specs/bibles.json`) names every file in `data/sources` that goes into the
//! database, with its sha256 and its verse count per book.

use std::collections::HashSet;

use serde::Deserialize;

use crate::BuildError;

/// The spec bundled with the tool.
pub const BUNDLED: &str = include_str!("../specs/bibles.json");

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub version: u32,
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
    /// Its name in the sources folder.
    pub file: String,
    pub sha256: String,
    pub title: String,
    #[serde(default)]
    pub native_title: Option<String>,
    pub language: String,
    pub license: String,
    pub public_domain: bool,
    /// The file has stray spaces to clean up.
    #[serde(default)]
    pub tidy: bool,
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
        if spec.version != 2 {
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
    fn the_bundled_spec_is_consistent() {
        let s = Spec::parse(BUNDLED).unwrap();
        let codes: Vec<_> = s.translations.iter().map(|t| t.code.as_str()).collect();
        assert_eq!(codes, ["AMP", "ESV", "KJV", "NASB", "NIV", "NKJV", "NLT", "OYCB", "BSRK", "BIUO", "SPARV", "PORBLIVRE"]);
        let bsrk = &s.translations[8];
        assert_eq!(bsrk.verses, 31087);
        assert!(s.cross_references.is_some());
    }

    #[test]
    fn inconsistent_specs_are_rejected() {
        let one = |counts: &str, verses: u32| {
            format!(r#"{{"version":2,"translations":[{{"code":"KJV","file":"KJV.json","sha256":"x","title":"x","license":"x","public_domain":true,"language":"en","verses":{verses},"book_verse_counts":{counts}}}]}}"#)
        };
        let ones = format!("[{}]", vec!["1"; 66].join(","));
        assert!(Spec::parse(&one(&ones, 66)).is_ok());
        assert!(Spec::parse(&one(&ones, 67)).is_err());
        assert!(Spec::parse(&one("[1,2]", 3)).is_err());
    }
}
