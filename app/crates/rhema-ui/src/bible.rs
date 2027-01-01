//! What the desk needs from a Bible beyond [`VerseLookup`]: the installed translations, book
//! names and keyword search. `rhema-bible::VerseStore` implements it when it lands; until then
//! `rhema-app` runs on an in-memory demo Bible.

use rhema_core::canon::{self, BOOKS};
use rhema_core::{Passage, PassageRef, TranslationCode, VerseLookup};

/// What Settings says about a translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    pub title: String,
    pub licence: String,
}

pub trait BibleView: VerseLookup {
    /// Installed translation codes, in picker order.
    fn translations(&self) -> Vec<TranslationCode>;
    /// The translations the desk uses from now on. They may be made quicker to read; every other one
    /// still answers. Never waits.
    fn in_use(&self, _primary: &TranslationCode, _secondary: Option<&TranslationCode>) {}
    /// The translation's full name and who allows its use, where known.
    fn about(&self, _code: &TranslationCode) -> Option<Translation> {
        None
    }
    /// The book's display name in `code`; English canon name by default.
    fn book_name(&self, _code: &TranslationCode, book: u8) -> String {
        canon::book(book).map_or_else(|| "?".to_owned(), |b| b.english.to_owned())
    }
    /// Verses whose text contains every word of `query`, in canonical order.
    fn keyword_search(&self, code: &TranslationCode, query: &str, limit: usize) -> Vec<PassageRef>;
}

/// `John 3:16`, `John 3:16–18`, in the translation's book names.
pub fn passage_label(bible: &dyn BibleView, code: &TranslationCode, p: Passage) -> String {
    let mut name = bible.book_name(code, p.book);
    // One psalm reads "Psalm 23:1", the book "Psalms".
    if p.book == 19 && name == "Psalms" {
        name = "Psalm".to_owned();
    }
    if p.start == p.end {
        format!("{name} {}:{}", p.chapter, p.start)
    } else {
        format!("{name} {}:{}–{}", p.chapter, p.start, p.end)
    }
}

/// A typed reference: a book and chapter, optionally a verse or a verse range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypedRef {
    pub book: u8,
    pub chapter: u16,
    pub verse: Option<u16>,
    pub end: Option<u16>,
}

impl TypedRef {
    pub fn passage(&self) -> Option<Passage> {
        let r = PassageRef::new(self.book, self.chapter, self.verse.unwrap_or(1))?;
        match self.end {
            Some(e) => Passage::range(r, e),
            None => Some(Passage::verse(r)),
        }
    }
}

const ALIASES: &[(&str, u8)] = &[
    ("jn", 43),
    ("jhn", 43),
    ("ps", 19),
    ("psa", 19),
    ("psalm", 19),
    ("pr", 20),
    ("prov", 20),
    ("mt", 40),
    ("mk", 41),
    ("lk", 42),
    ("ro", 45),
    ("rom", 45),
    ("heb", 58),
    ("jas", 59),
    ("ja", 59),
    ("rev", 66),
    ("song", 22),
    ("sos", 22),
    ("eph", 49),
    ("phil", 50),
    ("phm", 57),
    ("jud", 7),
    ("judg", 7),
    ("jude", 65),
];

/// Resolves a book from a typed name: aliases, USFM codes, then the first canon book whose
/// English name starts with what was typed ("1 sam" → 1 Samuel, "gen" → Genesis). The number of a
/// book can also be said or written out ("First Samuel", "1st Samuel", "II Kings").
pub fn match_book(typed: &str) -> Option<u8> {
    let numbered = typed.trim_start().split_once(char::is_whitespace).and_then(|(first, rest)| {
        let n = match first.trim_end_matches('.').to_lowercase().as_str() {
            "i" | "1st" | "first" => '1',
            "ii" | "2nd" | "second" => '2',
            "iii" | "3rd" | "third" => '3',
            _ => return None,
        };
        rest.chars().any(char::is_alphabetic).then(|| format!("{n} {rest}"))
    });
    let typed = numbered.as_deref().unwrap_or(typed);
    let key: String = typed
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if key.is_empty() || key.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(&(_, n)) = ALIASES.iter().find(|(a, _)| *a == key) {
        return Some(n);
    }
    let norm = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    BOOKS
        .iter()
        .find(|b| b.usfm.eq_ignore_ascii_case(&key))
        .or_else(|| {
            BOOKS
                .iter()
                .find(|b| norm(b.english).starts_with(&key) && key.len() >= 2)
        })
        .map(|b| b.number)
}

/// Parses `john 3:16`, `Jn 3 16`, `1 sam 3`, `gen 1:9-11`, `JA 2 2`.
pub fn parse_reference(input: &str) -> Option<TypedRef> {
    let s = input.trim();
    // Split off the trailing numbers; a leading digit belongs to the book ("1 John").
    let bytes: Vec<char> = s.chars().collect();
    let mut idx = bytes.len();
    while idx > 0
        && (bytes[idx - 1].is_ascii_digit()
            || matches!(bytes[idx - 1], ':' | '.' | ' ' | '-' | '–'))
    {
        idx -= 1;
    }
    // Keep a leading book number such as "1 " in "1 John 4".
    if idx == 0 {
        return None;
    }
    let book_part: String = bytes[..idx].iter().collect();
    let nums_part: String = bytes[idx..].iter().collect();
    let book = match_book(&book_part)?;
    let nums: Vec<u16> = nums_part
        .split(|c: char| !c.is_ascii_digit())
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse().ok())
        .collect();
    let info = canon::book(book)?;
    let (chapter, verse, end) = match nums.as_slice() {
        [] => (1, None, None),
        [c] => (*c, None, None),
        [c, v] => (*c, Some(*v), None),
        [c, v, e, ..] => (*c, Some(*v), (*e > *v).then_some(*e)),
    };
    (chapter >= 1 && chapter <= info.chapters).then_some(TypedRef {
        book,
        chapter,
        verse,
        end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_reference_shapes() {
        let r = |s: &str| parse_reference(s).map(|t| (t.book, t.chapter, t.verse, t.end));
        assert_eq!(r("John 3:16"), Some((43, 3, Some(16), None)));
        assert_eq!(r("jn 3 16"), Some((43, 3, Some(16), None)));
        assert_eq!(r("1 sam 3"), Some((9, 3, None, None)));
        assert_eq!(r("1 John 4:9"), Some((62, 4, Some(9), None)));
        for typed in ["First Samuel 3:4", "1st Samuel 3:4", "I Samuel 3:4", "i sam 3 4", "1Samuel 3:4"] {
            assert_eq!(r(typed), Some((9, 3, Some(4), None)), "{typed}");
        }
        assert_eq!(r("II Kings 2:11"), Some((12, 2, Some(11), None)));
        assert_eq!(r("third john 1:4"), Some((64, 1, Some(4), None)));
        assert_eq!(r("is 40:31"), Some((23, 40, Some(31), None)), "Isaiah is not a first book");
        assert_eq!(r("gen 1:9-11"), Some((1, 1, Some(9), Some(11))));
        assert_eq!(r("JA 2 2"), Some((59, 2, Some(2), None)));
        assert_eq!(r("Psalm 23"), Some((19, 23, None, None)));
        assert_eq!(r("John 22:1"), None, "John has 21 chapters");
        assert_eq!(r("love"), None);
        assert_eq!(r("3:16"), None);
    }
}
