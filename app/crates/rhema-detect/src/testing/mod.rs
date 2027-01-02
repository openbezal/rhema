//! Fixtures for tests and the replay tool: a [`VerseLookup`] with real KJV versification (synthetic
//! text except for a handful of real KJV verses) and an in-memory [`PassageSearch`]. These stand
//! in for `rhema-bible` until it lands; nothing in the actor depends on them.

mod versification;

use std::collections::HashMap;
use std::sync::Arc;

use rhema_core::{PassageRef, TranslationCode, VerseLookup};

use crate::paraphrase::{FtsHit, FtsQuery, FtsTier, PassageSearch, Rarity, VectorHit};
use crate::text;

/// Real KJV text for the verses the corpus reads or quotes (public domain).
const KJV: &str = include_str!("kjv.txt");

/// Verse count of a chapter in the fixture versification.
pub fn max_verse(book: u8, chapter: u16) -> Option<u16> {
    let ch = versification::MAX_VERSES.get(usize::from(book))?;
    ch.get(usize::from(chapter).checked_sub(1)?).copied()
}

/// A [`VerseLookup`] over the fixture versification. Every installed translation shares it.
#[derive(Clone, Debug)]
pub struct FixtureBible {
    installed: Vec<TranslationCode>,
    texts: HashMap<PassageRef, Arc<str>>,
    synthetic: Arc<str>,
}

impl FixtureBible {
    /// KJV, NIV and NKJV installed.
    pub fn new() -> Self {
        Self::with_installed(&["KJV", "NIV", "NKJV"])
    }

    pub fn with_installed(codes: &[&str]) -> Self {
        let mut texts = HashMap::new();
        for line in KJV.lines() {
            let mut it = line.splitn(4, '|');
            let (Some(b), Some(c), Some(v), Some(t)) = (it.next(), it.next(), it.next(), it.next())
            else {
                continue;
            };
            let (Ok(book), Ok(chapter), Ok(verse)) = (b.parse(), c.parse(), v.parse()) else {
                continue;
            };
            texts.insert(
                PassageRef {
                    book,
                    chapter,
                    verse,
                },
                Arc::from(t),
            );
        }
        Self {
            installed: codes
                .iter()
                .filter_map(|c| TranslationCode::new(c).ok())
                .collect(),
            texts,
            synthetic: Arc::from("…"),
        }
    }

    /// Verses with real text.
    pub fn real_verses(&self) -> impl Iterator<Item = (&PassageRef, &Arc<str>)> {
        self.texts.iter()
    }
}

impl Default for FixtureBible {
    fn default() -> Self {
        Self::new()
    }
}

impl VerseLookup for FixtureBible {
    fn text(&self, code: &TranslationCode, verse: PassageRef) -> Option<Arc<str>> {
        if !self.installed.contains(code) {
            return None;
        }
        let max = max_verse(verse.book, verse.chapter)?;
        if verse.verse == 0 || verse.verse > max {
            return None;
        }
        Some(
            self.texts
                .get(&verse)
                .cloned()
                .unwrap_or_else(|| self.synthetic.clone()),
        )
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        max_verse(book, chapter)
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        self.installed.contains(code)
    }
}

type VectorFn = dyn Fn(&str) -> Vec<VectorHit> + Send + Sync;

/// An in-memory stand-in for the FTS5 search over the fixture's real verses. BM25 is approximated
/// by the negative count of matched query words (lower is better, like SQLite).
pub struct FixtureSearch {
    verses: Vec<(PassageRef, Vec<String>)>,
    translation: TranslationCode,
    rarity: Rarity,
    vectors: Option<Box<VectorFn>>,
}

impl FixtureSearch {
    pub fn new(bible: &FixtureBible) -> Self {
        let mut verses: Vec<(PassageRef, Vec<String>)> = bible
            .real_verses()
            .map(|(r, t)| (*r, text::words(t)))
            .collect();
        verses.sort_by_key(|(r, _)| *r);
        // The size of a whole Bible, so words weigh about what they do in one.
        let texts = bible.real_verses().map(|(_, t)| &**t);
        let rarity = Rarity::new(texts.chain(std::iter::repeat_n("the and of", 31_000)));
        Self {
            verses,
            translation: TranslationCode::new("KJV").expect("valid"),
            rarity,
            vectors: None,
        }
    }

    /// Enable "embeddings" with a scripted nearest-neighbour function.
    pub fn with_vectors(
        mut self,
        f: impl Fn(&str) -> Vec<VectorHit> + Send + Sync + 'static,
    ) -> Self {
        self.vectors = Some(Box::new(f));
        self
    }
}

impl PassageSearch for FixtureSearch {
    fn fts(&self, q: &FtsQuery, limit: usize) -> Vec<FtsHit> {
        let mut hits: Vec<FtsHit> = Vec::new();
        for (r, words) in &self.verses {
            let score = match q.tier {
                FtsTier::Phrase => {
                    let n = q.terms.len();
                    (n > 0 && words.windows(n).any(|w| w == q.terms.as_slice()))
                        .then_some(-(n as f64))
                }
                FtsTier::And => q
                    .terms
                    .iter()
                    .all(|t| words.contains(t))
                    .then_some(-(q.terms.len() as f64)),
                FtsTier::Or => {
                    let n = q.terms.iter().filter(|t| words.contains(t)).count();
                    (n > 0).then_some(-(n as f64))
                }
            };
            if let Some(bm25) = score {
                hits.push(FtsHit {
                    verse: *r,
                    translation: self.translation.clone(),
                    bm25: bm25 + words.len() as f64 * 1e-3,
                });
            }
        }
        hits.sort_by(|a, b| a.bm25.total_cmp(&b.bm25));
        hits.truncate(limit);
        hits
    }

    fn nearest(&self, text: &str, _k: usize) -> Option<Vec<VectorHit>> {
        self.vectors.as_ref().map(|f| f(text))
    }

    fn translations(&self) -> &[TranslationCode] {
        std::slice::from_ref(&self.translation)
    }

    fn rarity(&self) -> &Rarity {
        &self.rarity
    }
}
