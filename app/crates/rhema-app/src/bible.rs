//! The real Bible: every installed translation resident in a [`VerseStore`], plus a database
//! connection for keyword search.
//!
//! All translations are loaded at startup (about 5 MB each), so switching primary or secondary
//! never waits on the disk and Present always resolves inside `Core::apply` (ARCH §3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rhema_bible::{BibleDb, BibleError, VerseStore};
use rhema_core::{PassageRef, TranslationCode, VerseLookup};
use rhema_ui::BibleView;
use rhema_ui::bible::Translation;

use crate::services::listen::search::{BibleSearch, MeaningFiles};

pub struct RealBible {
    store: VerseStore,
    /// `rusqlite::Connection` is not `Sync`; search is rare and short, so a mutex is enough.
    db: Mutex<BibleDb>,
    order: Vec<TranslationCode>,
    titles: BTreeMap<TranslationCode, Translation>,
}

impl RealBible {
    pub fn open(path: &Path) -> Result<Self, BibleError> {
        let db = BibleDb::open(path)?;
        let catalog = db.catalog().clone();
        let order: Vec<TranslationCode> = catalog
            .translations
            .iter()
            .map(|t| t.code.clone())
            .collect();
        let about = |t: &rhema_bible::TranslationInfo| Translation {
            title: t.title.clone(),
            licence: t.license.clone(),
        };
        let titles = catalog
            .translations
            .iter()
            .map(|t| (t.code.clone(), about(t)))
            .collect();
        let mut store = VerseStore::with_lru(catalog, order.len());
        for code in &order {
            store.insert(db.load_translation(code)?);
        }
        Ok(Self {
            store,
            db: Mutex::new(db),
            order,
            titles,
        })
    }

    /// Paraphrase search on a connection of its own.
    pub fn search(&self) -> Result<BibleSearch, BibleError> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(BibleSearch::new(db.connect_another()?, meaning_files(db.path())))
    }

    /// KJV if installed, else the first installed translation.
    pub fn default_primary(&self) -> Option<TranslationCode> {
        self.order.iter().find(|c| c.as_str() == "KJV").or(self.order.first()).cloned()
    }
}

impl VerseLookup for RealBible {
    fn text(&self, code: &TranslationCode, verse: PassageRef) -> Option<Arc<str>> {
        self.store.text(code, verse)
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.store.max_verse(book, chapter)
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        self.store.has_translation(code)
    }
}

impl BibleView for RealBible {
    fn translations(&self) -> Vec<TranslationCode> {
        self.order.clone()
    }
    fn about(&self, code: &TranslationCode) -> Option<Translation> {
        self.titles.get(code).cloned()
    }
    fn book_name(&self, code: &TranslationCode, book: u8) -> String {
        self.store
            .get(code)
            .and_then(|t| t.book_name(book))
            .map(str::to_owned)
            .or_else(|| rhema_core::canon::book(book).map(|b| b.english.to_owned()))
            .unwrap_or_else(|| "?".to_owned())
    }
    fn keyword_search(&self, code: &TranslationCode, query: &str, limit: usize) -> Vec<PassageRef> {
        let Ok(db) = self.db.lock() else { return Vec::new() };
        match db.search_typed(query, code, limit) {
            Ok(hits) => hits.into_iter().map(|h| h.verse.passage).collect(),
            Err(e) => {
                eprintln!("rhema: search failed: {e}");
                Vec::new()
            }
        }
    }
}

/// The index beside the Bible at `bible`, and the model in `models/leaf-ir` next to that folder.
fn meaning_files(bible: &Path) -> Option<MeaningFiles> {
    let index = bible.with_file_name(rhema_meaning::INDEX_FILE);
    let model = bible.parent()?.parent()?.join("models/leaf-ir");
    (index.is_file() && model.join(rhema_meaning::MODEL_FILE).is_file()).then_some(MeaningFiles { model, index })
}

/// Where the built Bible lives: `$RHEMA_BIBLE_DB`, then `data/bible.sqlite3` next to the
/// executable or in any parent directory (a dev checkout), else `None`.
pub fn locate() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RHEMA_BIBLE_DB") {
        return Some(PathBuf::from(p));
    }
    let mut starts = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        starts.push(exe);
    }
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }
    starts.iter().flat_map(|s| s.ancestors()).map(|d| d.join("data/bible.sqlite3")).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use rhema_detect::PassageSearch;

    use super::*;

    #[test]
    fn the_real_bible_is_searched_by_meaning() {
        let Some(path) = locate().filter(|p| meaning_files(p).is_some()) else {
            eprintln!("skipped: the Bible, the model or the index is not here");
            return;
        };
        let search = RealBible::open(&path).unwrap().search().unwrap();
        // Hardly a word of Philippians 4:6.
        let near = search.nearest("stop being anxious and pray about it with thanksgiving instead", 3).expect("the model loads");
        assert!(near.iter().any(|n| (n.verse.book, n.verse.chapter, n.verse.verse) == (50, 4, 6)), "{near:?}");
    }
}
