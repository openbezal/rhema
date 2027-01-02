//! Verse identity (06-data §4.4). A verse is always canonical book/chapter/verse plus a
//! translation **code**; database row ids never leave the Bible crate.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::canon;

/// A validated translation code: 2–8 characters of `A–Z` and `0–9`, stored uppercase.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TranslationCode(Arc<str>);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid translation code {0:?}: use 1–32 letters, digits, dots, dashes or underscores, starting with a letter or digit")]
pub struct BadCode(pub String);

impl TranslationCode {
    pub fn new(code: &str) -> Result<Self, BadCode> {
        let up = code.trim().to_ascii_uppercase();
        // DATA-31: `^[A-Z0-9][A-Z0-9._-]{0,31}$`, compared after trim and uppercase.
        let alnum = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
        let bytes = up.as_bytes();
        let ok = (1..=32).contains(&bytes.len())
            && alnum(bytes[0])
            && bytes.iter().all(|&b| alnum(b) || matches!(b, b'.' | b'_' | b'-'));
        if ok { Ok(Self(up.into())) } else { Err(BadCode(code.to_owned())) }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for TranslationCode {
    type Error = BadCode;
    fn try_from(s: String) -> Result<Self, BadCode> {
        Self::new(&s)
    }
}
impl From<TranslationCode> for String {
    fn from(c: TranslationCode) -> String {
        c.0.to_string()
    }
}
impl fmt::Display for TranslationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl fmt::Debug for TranslationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A single verse address, independent of translation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub struct PassageRef {
    pub book: u8,
    pub chapter: u16,
    pub verse: u16,
}

impl PassageRef {
    /// `None` unless the book exists, the chapter is within the book, and chapter and verse are ≥ 1.
    /// Whether the verse exists in a chapter is a versification question for the Bible store.
    pub fn new(book: u8, chapter: u16, verse: u16) -> Option<Self> {
        let b = canon::book(book)?;
        (chapter >= 1 && chapter <= b.chapters && verse >= 1).then_some(Self { book, chapter, verse })
    }
}

/// A run of consecutive verses in one chapter, independent of translation. `start == end` is a
/// single verse.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Passage {
    pub book: u8,
    pub chapter: u16,
    pub start: u16,
    pub end: u16,
}

impl Passage {
    pub fn verse(r: PassageRef) -> Self {
        Self { book: r.book, chapter: r.chapter, start: r.verse, end: r.verse }
    }
    pub fn range(r: PassageRef, end: u16) -> Option<Self> {
        (end >= r.verse).then_some(Self { book: r.book, chapter: r.chapter, start: r.verse, end })
    }
    pub fn first(&self) -> PassageRef {
        PassageRef { book: self.book, chapter: self.chapter, verse: self.start }
    }
    pub fn last(&self) -> PassageRef {
        PassageRef { book: self.book, chapter: self.chapter, verse: self.end }
    }
    /// Verse count; 0 for a malformed passage (`end < start`), which never resolves.
    pub fn len(&self) -> u16 {
        if self.end < self.start { 0 } else { self.end - self.start + 1 }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn verses(&self) -> impl Iterator<Item = PassageRef> + '_ {
        (self.start..=self.end).map(|v| PassageRef { book: self.book, chapter: self.chapter, verse: v })
    }
    /// `John 3:16` or `John 3:16–18`, with the book called `name`.
    pub fn named(&self, name: &str) -> String {
        if self.start == self.end {
            format!("{name} {}:{}", self.chapter, self.start)
        } else {
            format!("{name} {}:{}–{}", self.chapter, self.start, self.end)
        }
    }
    /// Same canonical verses, regardless of translation (queue de-duplication, Live matching).
    pub fn same_as(&self, other: &Passage) -> bool {
        self == other
    }
}

impl fmt::Display for Passage {
    /// English canonical form, e.g. `John 3:16` or `John 3:16–18`. Display names per translation
    /// come from the Bible store; this is for logs and fallbacks.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.named(canon::book(self.book).map_or("?", |b| b.english)))
    }
}

/// One verse in one translation.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct VerseRef {
    pub translation: TranslationCode,
    #[serde(flatten)]
    pub passage: PassageRef,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_validated_and_uppercased() {
        assert_eq!(TranslationCode::new(" nkjv ").unwrap().as_str(), "NKJV");
        assert_eq!(TranslationCode::new("PorBLivre").unwrap().as_str(), "PORBLIVRE");
        assert_eq!(TranslationCode::new("eng-web_1.0").unwrap().as_str(), "ENG-WEB_1.0");
        assert!(TranslationCode::new("K").is_ok());
        assert!(TranslationCode::new("").is_err());
        assert!(TranslationCode::new("NK JV").is_err());
        assert!(TranslationCode::new("-KJV").is_err());
        assert!(TranslationCode::new(&"A".repeat(32)).is_ok());
        assert!(TranslationCode::new(&"A".repeat(33)).is_err());
    }

    #[test]
    fn refs_respect_the_canon() {
        assert!(PassageRef::new(43, 3, 16).is_some());
        assert!(PassageRef::new(43, 22, 1).is_none(), "John has 21 chapters");
        assert!(PassageRef::new(67, 1, 1).is_none());
        assert!(PassageRef::new(1, 1, 0).is_none());
    }

    #[test]
    fn json_shape_matches_spec() {
        let v = VerseRef { translation: TranslationCode::new("ESV").unwrap(), passage: PassageRef::new(43, 3, 16).unwrap() };
        let j = serde_json::to_string(&v).unwrap();
        assert_eq!(j, r#"{"translation":"ESV","book":43,"chapter":3,"verse":16}"#);
        assert_eq!(serde_json::from_str::<VerseRef>(&j).unwrap(), v);
        assert!(serde_json::from_str::<VerseRef>(r#"{"translation":"x y","book":43,"chapter":3,"verse":16}"#).is_err());
    }

    #[test]
    fn passage_display() {
        let p = Passage::range(PassageRef::new(43, 3, 16).unwrap(), 18).unwrap();
        assert_eq!(p.to_string(), "John 3:16–18");
        assert_eq!(p.len(), 3);
    }
}
