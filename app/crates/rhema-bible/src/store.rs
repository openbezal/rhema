//! In-memory translations and the [`VerseStore`] that Core reads during `apply` (ARCH §3).

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot<'a> {
    Absent,
    /// A row the source keeps as an empty omission placeholder (e.g. Matt 17:21 in the ESV). It
    /// is never shown as a verse (§2 invariant 3); lookups treat it as missing.
    Omitted,
    Text(&'a str),
}

/// Set on the start of an omission placeholder, which has no text of its own.
const OMITTED: u32 = 1 << 31;

/// One verse of a chapter listing for the Bible panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterVerse {
    pub verse: u16,
    /// `None` for an omission placeholder in this translation (show the number, no text).
    pub text: Option<Arc<str>>,
}

/// A whole translation held in memory (~4.5 MB), immutable once loaded. All its text is one block:
/// a piece of memory for each verse would cost as much again.
#[derive(Debug)]
pub struct Translation {
    info: TranslationInfo,
    /// Indexed by book number − 1; always 66 entries.
    books: Vec<BookName>,
    text: Box<str>,
    /// Where each verse begins in `text`, perhaps [`OMITTED`]; it ends where the next begins. One
    /// that is empty and not marked is absent.
    starts: Box<[u32]>,
    /// The first verse of each chapter in `starts`, chapters counted through the whole Bible.
    chapters: Box<[u32]>,
}

/// Chapters in the books before `book`, which is in the canon.
fn chapters_before(book: u8) -> usize {
    canon::BOOKS.iter().take(usize::from(book) - 1).map(|b| usize::from(b.chapters)).sum()
}

/// A [`Translation`] being read, verse by verse in order.
pub(crate) struct Builder {
    text: String,
    starts: Vec<u32>,
    chapters: Vec<u32>,
}

impl Builder {
    pub(crate) fn new() -> Self {
        Self { text: String::new(), starts: Vec::new(), chapters: Vec::new() }
    }

    fn end(&self) -> Option<u32> {
        u32::try_from(self.text.len()).ok().filter(|n| n & OMITTED == 0)
    }

    /// Adds the next verse; `text` empty (after trim) marks an omission placeholder. Returns `false`
    /// for coordinates outside the canon, or not after the verse before.
    pub(crate) fn push(&mut self, book: u8, chapter: u16, verse: u16, text: &str) -> bool {
        if canon::book(book).is_none_or(|b| chapter == 0 || chapter > b.chapters) || verse == 0 {
            return false;
        }
        let (at, Some(start)) = (chapters_before(book) + usize::from(chapter), self.end()) else { return false };
        let Ok(next) = u32::try_from(self.starts.len()) else { return false };
        if self.chapters.len() > at {
            return false;
        }
        self.chapters.resize(at, next);
        let slot = self.chapters[at - 1] as usize + usize::from(verse - 1);
        if slot < self.starts.len() {
            return false;
        }
        self.starts.resize(slot, start);
        if text.trim().is_empty() {
            self.starts.push(start | OMITTED);
        } else {
            self.starts.push(start);
            self.text.push_str(text);
        }
        true
    }

    /// `None` when there is more text than any Bible has.
    pub(crate) fn finish(mut self, info: TranslationInfo, books: Vec<BookName>) -> Option<Translation> {
        let last = u32::try_from(self.starts.len()).ok()?;
        self.starts.push(self.end()?);
        let chapters: usize = canon::BOOKS.iter().map(|b| usize::from(b.chapters)).sum();
        self.chapters.resize(chapters + 1, last);
        Some(Translation { info, books, text: self.text.into(), starts: self.starts.into(), chapters: self.chapters.into() })
    }
}

impl Translation {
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

    /// The places of a chapter's verses in `starts`. `None` outside the canon.
    fn places(&self, book: u8, chapter: u16) -> Option<Range<usize>> {
        canon::book(book).filter(|b| (1..=b.chapters).contains(&chapter))?;
        let at = chapters_before(book) + usize::from(chapter) - 1;
        Some(*self.chapters.get(at)? as usize..*self.chapters.get(at + 1)? as usize)
    }

    fn slot(&self, place: usize) -> Slot<'_> {
        let start = self.starts[place];
        let text = &self.text[(start & !OMITTED) as usize..(self.starts[place + 1] & !OMITTED) as usize];
        match text {
            "" if start & OMITTED != 0 => Slot::Omitted,
            "" => Slot::Absent,
            text => Slot::Text(text),
        }
    }

    /// The verse text, or `None` when this translation lacks it (absent or an omission
    /// placeholder). Never another translation's text (DATA-17).
    pub fn text(&self, r: PassageRef) -> Option<Arc<str>> {
        let mut places = self.places(r.book, r.chapter)?;
        match self.slot(places.nth(usize::from(r.verse).checked_sub(1)?)?) {
            Slot::Text(t) => Some(t.into()),
            Slot::Absent | Slot::Omitted => None,
        }
    }

    /// The text of every verse this translation has, in order.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        (0..self.starts.len() - 1).filter_map(|i| match self.slot(i) {
            Slot::Text(t) => Some(t),
            Slot::Absent | Slot::Omitted => None,
        })
    }

    /// The verses of `p` this translation has, in order. Empty means the whole passage is missing.
    pub fn passage(&self, p: &Passage) -> Vec<(PassageRef, Arc<str>)> {
        p.verses().filter_map(|r| self.text(r).map(|t| (r, t))).collect()
    }

    /// Chapters this translation has for `book` (the canon count when the book is complete).
    pub fn chapter_count(&self, book: u8) -> u16 {
        let Some(b) = canon::book(book) else { return 0 };
        (1..=b.chapters).rev().find(|c| self.places(book, *c).is_some_and(|p| !p.is_empty())).unwrap_or(0)
    }

    /// The chapter listing for the Bible panel: every verse row the source has, in order.
    /// `None` when the chapter is not in the canon or this translation has no verse in it.
    pub fn chapter(&self, book: u8, chapter: u16) -> Option<Vec<ChapterVerse>> {
        let out: Vec<ChapterVerse> = self
            .places(book, chapter)?
            .zip(1..)
            .filter_map(|(place, verse)| match self.slot(place) {
                Slot::Absent => None,
                Slot::Omitted => Some(ChapterVerse { verse, text: None }),
                Slot::Text(t) => Some(ChapterVerse { verse, text: Some(t.into()) }),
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
