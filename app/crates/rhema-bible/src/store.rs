//! In-memory translations and the [`VerseStore`] that Core reads during `apply` (ARCH §3).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use rhema_core::canon;
use rhema_core::{Passage, PassageRef, TranslationCode, VerseLookup};

/// Catalogue facts about one installed translation (the `translations` table).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationInfo {
    pub code: TranslationCode,
    pub title: String,
    pub native_title: Option<String>,
    /// BCP-47 language tag (`en`, `yo`, `ha`, `ig`).
    pub language: String,
    pub license: String,
    pub public_domain: bool,
    /// Path of the notice file relative to the bundled `licenses/` dir parent (DATA-08).
    pub notice_file: String,
    pub sort_order: i64,
    pub verse_count: u32,
}

/// What is installed, plus the versification table. Shared by every [`crate::BibleDb`]
/// connection and by the [`VerseStore`].
#[derive(Debug)]
pub struct Catalog {
    /// Installed translations in `sort_order`.
    pub translations: Vec<TranslationInfo>,
    /// `chapter_max_verse`, the maximum over all bundled translations (DATA-18).
    pub(crate) chapter_max: HashMap<(u8, u16), u16>,
}

impl Catalog {
    pub fn get(&self, code: &TranslationCode) -> Option<&TranslationInfo> {
        self.translations.iter().find(|t| &t.code == code)
    }
    pub fn has(&self, code: &TranslationCode) -> bool {
        self.get(code).is_some()
    }
    pub fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.chapter_max.get(&(book, chapter)).copied()
    }
    /// Codes whose language matches `language` (the default detection set, DATA-21).
    pub fn codes_for_language(&self, language: &str) -> Vec<TranslationCode> {
        self.translations.iter().filter(|t| t.language.eq_ignore_ascii_case(language)).map(|t| t.code.clone()).collect()
    }
}

/// A translation's own name for a book (display only; identity stays the canonical number).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookName {
    pub name: String,
    pub abbreviation: String,
}

/// One verse slot. Absent verses stay absent and are never synthesised (DATA-04).
#[derive(Clone, Debug)]
enum Slot {
    Absent,
    /// A row the source keeps as an empty omission placeholder (e.g. Matt 17:21 in the ESV). It
    /// is never shown as a verse (§2 invariant 3); lookups treat it as missing.
    Omitted,
    Text(Arc<str>),
}

/// One verse of a chapter listing for the Bible panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterVerse {
    pub verse: u16,
    /// `None` for an omission placeholder in this translation (show the number, no text).
    pub text: Option<Arc<str>>,
}

/// A whole translation held in memory (~5 MB), immutable once loaded.
#[derive(Debug)]
pub struct Translation {
    info: TranslationInfo,
    /// Indexed by book number − 1; always 66 entries.
    books: Vec<BookName>,
    /// `[book − 1][chapter − 1][verse − 1]`.
    verses: Vec<Vec<Vec<Slot>>>,
}

impl Translation {
    pub(crate) fn new(info: TranslationInfo, books: Vec<BookName>) -> Self {
        let verses = canon::BOOKS.iter().map(|b| vec![Vec::new(); usize::from(b.chapters)]).collect();
        Self { info, books, verses }
    }

    /// Stores a verse; `text` empty (after trim) marks an omission placeholder. Returns `false`
    /// for coordinates outside the canon.
    pub(crate) fn put(&mut self, book: u8, chapter: u16, verse: u16, text: &str) -> bool {
        let Some(ch) = self
            .verses
            .get_mut(usize::from(book).wrapping_sub(1))
            .and_then(|b| b.get_mut(usize::from(chapter).wrapping_sub(1)))
        else {
            return false;
        };
        if verse == 0 {
            return false;
        }
        let i = usize::from(verse - 1);
        if ch.len() <= i {
            ch.resize(i + 1, Slot::Absent);
        }
        ch[i] = if text.trim().is_empty() { Slot::Omitted } else { Slot::Text(text.into()) };
        true
    }

    pub fn info(&self) -> &TranslationInfo {
        &self.info
    }
    pub fn code(&self) -> &TranslationCode {
        &self.info.code
    }

    /// This translation's name for `book`, falling back to the canonical English name.
    pub fn book_name(&self, book: u8) -> Option<&str> {
        let i = usize::from(book).checked_sub(1)?;
        match self.books.get(i) {
            Some(b) if !b.name.is_empty() => Some(&b.name),
            _ => canon::book(book).map(|b| b.english),
        }
    }
    pub fn book_abbreviation(&self, book: u8) -> Option<&str> {
        let i = usize::from(book).checked_sub(1)?;
        match self.books.get(i) {
            Some(b) if !b.abbreviation.is_empty() => Some(&b.abbreviation),
            _ => canon::book(book).map(|b| b.usfm),
        }
    }
    /// `"John 3:16"` / `"Jòhánù 3:16–18"` with this translation's book name.
    pub fn label(&self, p: &Passage) -> String {
        let name = self.book_name(p.book).unwrap_or("?");
        if p.start == p.end {
            format!("{name} {}:{}", p.chapter, p.start)
        } else {
            format!("{name} {}:{}–{}", p.chapter, p.start, p.end)
        }
    }

    fn slot(&self, r: PassageRef) -> Option<&Slot> {
        self.verses
            .get(usize::from(r.book).checked_sub(1)?)?
            .get(usize::from(r.chapter).checked_sub(1)?)?
            .get(usize::from(r.verse).checked_sub(1)?)
    }

    /// The verse text, or `None` when this translation lacks it (absent or an omission
    /// placeholder). Never another translation's text (DATA-17).
    pub fn text(&self, r: PassageRef) -> Option<Arc<str>> {
        match self.slot(r)? {
            Slot::Text(t) => Some(t.clone()),
            Slot::Absent | Slot::Omitted => None,
        }
    }

    /// The verses of `p` this translation has, in order. Empty means the whole passage is missing.
    pub fn passage(&self, p: &Passage) -> Vec<(PassageRef, Arc<str>)> {
        p.verses().filter_map(|r| self.text(r).map(|t| (r, t))).collect()
    }

    /// Chapters this translation has for `book` (the canon count when the book is complete).
    pub fn chapter_count(&self, book: u8) -> u16 {
        let Some(b) = usize::from(book).checked_sub(1).and_then(|i| self.verses.get(i)) else { return 0 };
        b.iter().rposition(|c| !c.is_empty()).map_or(0, |i| u16::try_from(i + 1).unwrap_or(u16::MAX))
    }

    /// The chapter listing for the Bible panel: every verse row the source has, in order.
    /// `None` when the chapter is not in the canon or this translation has no verse in it.
    pub fn chapter(&self, book: u8, chapter: u16) -> Option<Vec<ChapterVerse>> {
        let ch = self.verses.get(usize::from(book).checked_sub(1)?)?.get(usize::from(chapter).checked_sub(1)?)?;
        let out: Vec<ChapterVerse> = ch
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let verse = u16::try_from(i + 1).ok()?;
                match s {
                    Slot::Absent => None,
                    Slot::Omitted => Some(ChapterVerse { verse, text: None }),
                    Slot::Text(t) => Some(ChapterVerse { verse, text: Some(t.clone()) }),
                }
            })
            .collect();
        (!out.is_empty()).then_some(out)
    }
}

/// Default number of non-pinned translations kept resident besides primary and secondary.
pub const DEFAULT_LRU: usize = 2;

/// The resident translations: primary and secondary are pinned, plus a small LRU of others
/// (ARCH §3). A lookup is a memory read. Loading a translation is the caller's job
/// ([`crate::BibleDb::load_translation`], off the UI thread); the store only holds results.
#[derive(Debug)]
pub struct VerseStore {
    catalog: Arc<Catalog>,
    resident: HashMap<TranslationCode, Arc<Translation>>,
    primary: Option<TranslationCode>,
    secondary: Option<TranslationCode>,
    /// Non-pinned residents, most recently used last.
    lru: VecDeque<TranslationCode>,
    lru_capacity: usize,
}

impl VerseStore {
    pub fn new(catalog: Arc<Catalog>) -> Self {
        Self::with_lru(catalog, DEFAULT_LRU)
    }
    pub fn with_lru(catalog: Arc<Catalog>, lru_capacity: usize) -> Self {
        Self { catalog, resident: HashMap::new(), primary: None, secondary: None, lru: VecDeque::new(), lru_capacity }
    }

    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.catalog
    }
    pub fn primary(&self) -> Option<&TranslationCode> {
        self.primary.as_ref()
    }
    pub fn secondary(&self) -> Option<&TranslationCode> {
        self.secondary.as_ref()
    }

    /// Makes `t` resident. It joins the LRU unless it is primary or secondary.
    pub fn insert(&mut self, t: Arc<Translation>) {
        let code = t.code().clone();
        self.resident.insert(code.clone(), t);
        if !self.is_pinned(&code) {
            self.touch(&code);
        }
    }

    /// Pins `code` as primary. The translation itself must be [`insert`](Self::insert)ed.
    pub fn set_primary(&mut self, code: TranslationCode) {
        // Leave the LRU before the old primary joins it, so it can never evict the new one.
        self.lru.retain(|c| c != &code);
        if let Some(old) = self.primary.replace(code) {
            self.unpin(old);
        }
    }

    /// Pins `code` as secondary, or clears the secondary.
    pub fn set_secondary(&mut self, code: Option<TranslationCode>) {
        if let Some(c) = &code {
            self.lru.retain(|x| x != c);
        }
        if let Some(old) = std::mem::replace(&mut self.secondary, code) {
            self.unpin(old);
        }
    }

    /// Marks a non-pinned resident as recently used, evicting the least recent past capacity.
    pub fn touch(&mut self, code: &TranslationCode) {
        if self.is_pinned(code) || !self.resident.contains_key(code) {
            return;
        }
        self.lru.retain(|c| c != code);
        self.lru.push_back(code.clone());
        while self.lru.len() > self.lru_capacity {
            if let Some(old) = self.lru.pop_front() {
                self.resident.remove(&old);
            }
        }
    }

    pub fn is_resident(&self, code: &TranslationCode) -> bool {
        self.resident.contains_key(code)
    }
    pub fn get(&self, code: &TranslationCode) -> Option<&Arc<Translation>> {
        self.resident.get(code)
    }

    fn is_pinned(&self, code: &TranslationCode) -> bool {
        self.primary.as_ref() == Some(code) || self.secondary.as_ref() == Some(code)
    }
    fn unpin(&mut self, old: TranslationCode) {
        if !self.is_pinned(&old) && self.resident.contains_key(&old) {
            self.touch(&old);
        }
    }
}

impl VerseLookup for VerseStore {
    /// Resident translations only: a non-resident code reads as missing until it is loaded.
    fn text(&self, code: &TranslationCode, verse: PassageRef) -> Option<Arc<str>> {
        self.resident.get(code)?.text(verse)
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.catalog.max_verse(book, chapter)
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        self.catalog.has(code)
    }
}
