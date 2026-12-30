//! Per-translation validation (DATA-03, DATA-04). Every failure is collected and the build fails
//! if there is any.

use std::collections::{BTreeMap, HashSet};

use rhema_core::{TranslationCode, canon};
use unicode_normalization::UnicodeNormalization;

use crate::BuildError;
use crate::source::SourceTranslation;
use crate::spec::TranslationSpec;

/// Highest verse number in any chapter (Ps 119:176).
pub const MAX_VERSE: i64 = 176;

/// A translation that passed validation: books 1–66 in order, verses sorted canonically, text NFC.
#[derive(Clone, Debug)]
pub struct ValidTranslation {
    pub code: TranslationCode,
    pub title: String,
    pub native_title: Option<String>,
    pub language: String,
    pub license: String,
    pub public_domain: bool,
    /// `(name, abbreviation)` indexed by book number − 1.
    pub books: Vec<(String, String)>,
    /// `(book, chapter, verse, text)` in canonical order.
    pub verses: Vec<(u8, u16, u16, String)>,
    pub inputs: BTreeMap<String, String>,
    /// How many verses NFC normalisation changed.
    pub normalized: usize,
}

const MAX_REPORTED: usize = 25;

struct Errors {
    code: String,
    list: Vec<String>,
}

impl Errors {
    fn push(&mut self, msg: impl std::fmt::Display) {
        self.list.push(format!("{}: {msg}", self.code));
    }
}

pub fn validate(spec: &TranslationSpec, t: SourceTranslation) -> Result<ValidTranslation, BuildError> {
    let mut e = Errors { code: t.code.clone(), list: Vec::new() };
    let code = match TranslationCode::new(&t.code) {
        Ok(c) if c.as_str() == t.code => Some(c),
        _ => {
            e.push("is not a valid uppercase translation code");
            None
        }
    };
    if !t.language.eq_ignore_ascii_case(&spec.language) {
        e.push(format_args!("language is {:?}, spec says {:?}", t.language, spec.language));
    }
    if t.title.trim().is_empty() {
        e.push("has no title");
    }

    // Books: exactly 66, numbered 1–66, each once, named.
    let mut books: Vec<Option<(String, String)>> = vec![None; 66];
    for b in &t.books {
        match usize::try_from(b.number).ok().filter(|n| (1..=66).contains(n)) {
            None => e.push(format_args!("book number {} is out of range", b.number)),
            Some(n) if books[n - 1].is_some() => e.push(format_args!("book {n} is listed twice")),
            Some(n) => {
                if b.name.trim().is_empty() {
                    e.push(format_args!("book {n} has no name"));
                }
                books[n - 1] = Some((b.name.nfc().collect(), b.abbreviation.nfc().collect()));
            }
        }
    }
    let present = books.iter().filter(|b| b.is_some()).count();
    if present != 66 {
        e.push(format_args!("has {present} books, expected 66"));
    }

    // Verses.
    let allowed_empty = spec.allowed_empty_set()?;
    let mut seen: HashSet<(i64, i64, i64)> = HashSet::with_capacity(t.verses.len());
    let mut per_book = [0u32; 66];
    let mut chapters: Vec<HashSet<i64>> = vec![HashSet::new(); 66];
    let mut verses = Vec::with_capacity(t.verses.len());
    let mut normalized = 0;
    for v in t.verses {
        let at = format!("{}.{}.{}", v.book, v.chapter, v.verse);
        let Some(info) = u8::try_from(v.book).ok().and_then(canon::book) else {
            e.push(format_args!("verse {at}: book out of range"));
            continue;
        };
        if v.chapter < 1 || v.chapter > i64::from(info.chapters) {
            e.push(format_args!("verse {at}: {} has {} chapters", info.english, info.chapters));
            continue;
        }
        if v.verse < 1 || v.verse > MAX_VERSE {
            e.push(format_args!("verse {at}: verse number out of range 1–{MAX_VERSE}"));
            continue;
        }
        if !seen.insert((v.book, v.chapter, v.verse)) {
            e.push(format_args!("verse {at} appears twice"));
            continue;
        }
        if v.text.trim().is_empty() && !allowed_empty.contains(&(v.book, v.chapter, v.verse)) {
            e.push(format_args!("verse {at} ({} {}:{}) has empty text", info.english, v.chapter, v.verse));
        }
        let bi = usize::from(info.number - 1);
        per_book[bi] += 1;
        chapters[bi].insert(v.chapter);
        let text: String = if unicode_normalization::is_nfc(&v.text) {
            v.text
        } else {
            normalized += 1;
            v.text.nfc().collect()
        };
        // Range-checked above, so these conversions cannot fail.
        if let (Ok(c), Ok(n)) = (u16::try_from(v.chapter), u16::try_from(v.verse)) {
            verses.push((info.number, c, n, text));
        }
    }
    for info in canon::BOOKS.iter() {
        let bi = usize::from(info.number - 1);
        let have = per_book[bi];
        let want = spec.book_verse_counts[bi];
        if have != want {
            e.push(format_args!("{} has {have} verses, spec expects {want}", info.english));
        }
        let ch = chapters[bi].len();
        if ch != usize::from(info.chapters) {
            e.push(format_args!("{} has verses in {ch} chapters, the canon has {}", info.english, info.chapters));
        }
    }
    if verses.len() != spec.verses as usize {
        e.push(format_args!("has {} verses, spec expects {}", verses.len(), spec.verses));
    }

    if !e.list.is_empty() {
        let total = e.list.len();
        e.list.truncate(MAX_REPORTED);
        if total > MAX_REPORTED {
            e.list.push(format!("{}: … and {} more", e.code, total - MAX_REPORTED));
        }
        return Err(BuildError::Validation(e.list));
    }
    verses.sort_by_key(|a| (a.0, a.1, a.2));
    Ok(ValidTranslation {
        code: code.ok_or_else(|| BuildError::Validation(vec![format!("{}: invalid code", t.code)]))?,
        title: t.title.nfc().collect(),
        native_title: t.native_title.map(|s| s.nfc().collect()),
        language: t.language,
        license: t.license,
        public_domain: t.public_domain,
        books: books.into_iter().flatten().collect(),
        verses,
        inputs: t.inputs,
        normalized,
    })
}
