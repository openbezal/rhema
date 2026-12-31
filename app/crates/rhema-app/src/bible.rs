//! The real Bible: every installed translation resident in a [`VerseStore`], plus a database
//! connection for keyword search.
//!
//! All translations are loaded at startup (about 5 MB each), so switching primary or secondary
//! never waits on the disk and Present always resolves inside `Core::apply` (ARCH §3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use rhema_bible::{BibleDb, BibleError, VerseStore};
use rhema_core::{PassageRef, TranslationCode, VerseLookup};
use rhema_ui::BibleView;
use rhema_ui::bible::Translation;

use crate::services::listen::search::{BibleSearch, MeaningFiles};
use crate::services::setup;

pub struct RealBible {
    store: VerseStore,
    /// `rusqlite::Connection` is not `Sync`; search is rare and short, so a mutex is enough.
    db: Mutex<BibleDb>,
    order: Vec<TranslationCode>,
    titles: BTreeMap<TranslationCode, Translation>,
    meaning: Option<MeaningFiles>,
}

impl RealBible {
    pub fn open(path: &Path, meaning: Option<MeaningFiles>) -> Result<Self, BibleError> {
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
            meaning,
        })
    }

    /// Paraphrase search on a connection of its own.
    pub fn search(&self) -> Result<BibleSearch, BibleError> {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(BibleSearch::new(db.connect_another()?, self.meaning.clone()))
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

/// The Bible in use. When more translations arrive it is replaced under everyone who holds it.
pub struct LiveBible(RwLock<Arc<RealBible>>);

impl LiveBible {
    pub fn new(b: RealBible) -> Self {
        Self(RwLock::new(Arc::new(b)))
    }

    pub fn replace(&self, b: RealBible) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(b);
    }

    fn now(&self) -> Arc<RealBible> {
        self.0.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl VerseLookup for LiveBible {
    fn text(&self, code: &TranslationCode, verse: PassageRef) -> Option<Arc<str>> {
        self.now().text(code, verse)
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.now().max_verse(book, chapter)
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        self.now().has_translation(code)
    }
}

impl BibleView for LiveBible {
    fn translations(&self) -> Vec<TranslationCode> {
        self.now().translations()
    }
    fn about(&self, code: &TranslationCode) -> Option<Translation> {
        self.now().about(code)
    }
    fn book_name(&self, code: &TranslationCode, book: u8) -> String {
        self.now().book_name(code, book)
    }
    fn keyword_search(&self, code: &TranslationCode, query: &str, limit: usize) -> Vec<PassageRef> {
        self.now().keyword_search(code, query, limit)
    }
}

/// A Bible and what goes with it.
pub struct Found {
    pub bible: PathBuf,
    pub meaning: Option<MeaningFiles>,
}

/// The files beside the Bible at `bible`, as the build tools leave them.
fn beside(bible: PathBuf) -> Found {
    let (model, index) = (bible.with_file_name(rhema_meaning::MODEL_FILE), bible.with_file_name(rhema_meaning::INDEX_FILE));
    let meaning = (index.is_file() && model.is_file()).then_some(MeaningFiles { model, index });
    Found { bible, meaning }
}

/// Where the Bible is: `$RHEMA_BIBLE_DB`; what Rhema got for itself in `library`; the one that came
/// with the app, made ready there now; then `data/bible.sqlite3` in any folder above (a checkout).
pub fn locate(library: Option<&Path>, pack: Option<&Path>) -> Option<Found> {
    if let Some(p) = std::env::var_os("RHEMA_BIBLE_DB") {
        return Some(beside(PathBuf::from(p)));
    }
    if let Some(dir) = library {
        if let Some(found) = setup::current(dir) {
            return Some(found);
        }
        match pack.map(|pack| setup::first(dir, pack)) {
            Some(Ok(found)) => return Some(found),
            Some(Err(e)) => tracing::error!(target: "setup", "the Bible that came with Rhema: {e}"),
            None => {}
        }
    }
    let starts = [std::env::current_exe(), std::env::current_dir()];
    let above = starts.iter().flatten().flat_map(|s| s.ancestors()).map(|d| d.join("data/bible.sqlite3"));
    above.into_iter().find(|p| p.is_file()).map(beside)
}

#[cfg(test)]
mod tests {
    use rhema_detect::PassageSearch;

    use super::*;

    #[test]
    fn the_real_bible_is_searched_by_meaning() {
        let Some(found) = locate(None, None).filter(|f| f.meaning.is_some()) else {
            eprintln!("skipped: the Bible, the model or the index is not here");
            return;
        };
        let search = RealBible::open(&found.bible, found.meaning).unwrap().search().unwrap();
        // Hardly a word of Philippians 4:6.
        let near = search.nearest("stop being anxious and pray about it with thanksgiving instead", 3).expect("the model loads");
        assert!(near.iter().any(|n| (n.verse.book, n.verse.chapter, n.verse.verse) == (50, 4, 6)), "{near:?}");
    }
}
