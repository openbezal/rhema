//! The real Bible: the translations in use resident in a [`VerseStore`], and the database for the
//! rest and for keyword search.
//!
//! Every verse of every installed translation can be asked for at any time. One in memory answers in
//! well under a microsecond; any other is read from the file there and then, in some microseconds,
//! while the whole of it loads on a thread of its own if it is to be used. So nobody waits for a
//! translation, and none ever reads as missing because it was not loaded (ARCH §3).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Instant;

use rhema_bible::{BibleDb, BibleError, Catalog, VerseStore};
use rhema_core::{PassageRef, TranslationCode, VerseLookup};
use rhema_ui::BibleView;
use rhema_ui::bible::Translation;

use crate::services::listen::search::{BibleSearch, MeaningFiles};
use crate::services::setup;

/// What is in memory.
struct Held {
    store: VerseStore,
    /// Being loaded now.
    coming: BTreeSet<TranslationCode>,
}

/// Shared with the threads that load translations.
struct Shelf {
    held: RwLock<Held>,
    /// Reads single verses, for at most some microseconds at a time.
    file: Mutex<BibleDb>,
}

pub struct RealBible {
    shelf: Arc<Shelf>,
    catalog: Arc<Catalog>,
    /// Keyword search has a connection of its own, so that a slow one holds nobody up.
    /// `rusqlite::Connection` is not `Sync`; search is rare and short, so a mutex is enough.
    db: Mutex<BibleDb>,
    order: Vec<TranslationCode>,
    titles: BTreeMap<TranslationCode, Translation>,
    meaning: Option<MeaningFiles>,
}

impl Shelf {
    fn held(&self) -> RwLockReadGuard<'_, Held> {
        self.held.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self) -> RwLockWriteGuard<'_, Held> {
        self.held.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self) -> MutexGuard<'_, BibleDb> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings a whole translation into memory.
    fn load(&self, code: &TranslationCode) -> Result<(), BibleError> {
        if self.held().store.is_resident(code) {
            return Ok(());
        }
        // On a connection of its own: single verses are still read meanwhile.
        let db = self.file().connect_another()?;
        let t = db.load_translation(code)?;
        self.change().store.insert(t);
        Ok(())
    }
}

/// What a question the database could not answer comes to.
fn answer<T>(r: Result<Option<T>, BibleError>) -> Option<T> {
    r.unwrap_or_else(|e| {
        tracing::error!(target: "bible", "the Bible could not be read: {e}");
        None
    })
}

impl RealBible {
    /// Loads the translation the desk begins with, so a damaged file is noticed here.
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
        let held = Held { store: VerseStore::new(catalog.clone()), coming: BTreeSet::new() };
        let shelf = Arc::new(Shelf { held: RwLock::new(held), file: Mutex::new(db.connect_another()?) });
        let bible = Self {
            shelf,
            catalog,
            db: Mutex::new(db),
            order,
            titles,
            meaning,
        };
        if let Some(code) = bible.default_primary() {
            bible.shelf.load(&code)?;
        }
        Ok(bible)
    }

    /// Keeps these two in memory from now on. Returns the ones that are neither there nor coming,
    /// which the caller has to load.
    fn keep(&self, primary: &TranslationCode, secondary: Option<&TranslationCode>) -> Vec<TranslationCode> {
        let mut held = self.shelf.change();
        held.store.set_primary(primary.clone());
        held.store.set_secondary(secondary.cloned());
        let missing = [Some(primary), secondary].into_iter().flatten().filter(|c| self.catalog.has(c) && !held.store.is_resident(c));
        let missing: Vec<TranslationCode> = missing.cloned().collect();
        missing.into_iter().filter(|c| held.coming.insert(c.clone())).collect()
    }

    /// Loads one that [`keep`](Self::keep) gave. Without it every verse still comes from the file.
    fn bring(shelf: &Shelf, code: &TranslationCode) {
        let start = Instant::now();
        match shelf.load(code) {
            Ok(()) => tracing::info!(target: "bible", "{code} is in memory ({} ms)", start.elapsed().as_millis()),
            Err(e) => tracing::error!(target: "bible", "{code} could not be loaded: {e}"),
        }
        shelf.change().coming.remove(code);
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
        if let Some(t) = self.shelf.held().store.get(code) {
            return t.text(verse);
        }
        if !self.catalog.has(code) {
            return None;
        }
        answer(self.shelf.file().text(code, verse))
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.catalog.max_verse(book, chapter)
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        self.catalog.has(code)
    }
}

impl BibleView for RealBible {
    fn translations(&self) -> Vec<TranslationCode> {
        self.order.clone()
    }
    fn in_use(&self, primary: &TranslationCode, secondary: Option<&TranslationCode>) {
        for code in self.keep(primary, secondary) {
            let (shelf, c) = (self.shelf.clone(), code.clone());
            let loading = std::thread::Builder::new().name("rhema-bible".into()).spawn(move || Self::bring(&shelf, &c));
            if let Err(e) = loading {
                tracing::error!(target: "bible", "{code} could not be loaded: {e}");
                self.shelf.change().coming.remove(&code);
            }
        }
    }
    fn about(&self, code: &TranslationCode) -> Option<Translation> {
        self.titles.get(code).cloned()
    }
    fn book_name(&self, code: &TranslationCode, book: u8) -> String {
        let held = self.shelf.held().store.get(code).map(|t| t.book_name(book).map(str::to_owned));
        held.unwrap_or_else(|| answer(self.shelf.file().book_name(code, book)))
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
pub struct LiveBible {
    now: RwLock<Arc<RealBible>>,
    /// The translations the desk last said it uses.
    used: Mutex<Option<(TranslationCode, Option<TranslationCode>)>>,
}

impl LiveBible {
    pub fn new(b: RealBible) -> Self {
        Self { now: RwLock::new(Arc::new(b)), used: Mutex::new(None) }
    }

    /// Takes as long as loading the translations in use, so that they are as quick as before at once.
    pub fn replace(&self, b: RealBible) {
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((primary, secondary)) = used {
            b.keep(&primary, secondary.as_ref()).iter().for_each(|c| RealBible::bring(&b.shelf, c));
        }
        *self.now.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(b);
        // The desk may have chosen another meanwhile.
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((primary, secondary)) = used {
            self.now().in_use(&primary, secondary.as_ref());
        }
    }

    fn now(&self) -> Arc<RealBible> {
        self.now.read().unwrap_or_else(PoisonError::into_inner).clone()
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
    fn in_use(&self, primary: &TranslationCode, secondary: Option<&TranslationCode>) {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner) = Some((primary.clone(), secondary.cloned()));
        self.now().in_use(primary, secondary);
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
pub(crate) mod tests {
    use std::time::Duration;

    use rhema_bible::write::{TranslationText, manifest, write_db};
    use rhema_detect::PassageSearch;

    use super::*;

    pub const CODES: [&str; 6] = ["KJV", "ESV", "NIV", "NLT", "AMP", "OYCB"];

    pub fn code(c: &str) -> TranslationCode {
        TranslationCode::new(c).unwrap()
    }

    /// John 11:35 in the made-up translation `c`.
    pub fn wept(c: &str) -> String {
        format!("{c} Jesus wept.")
    }

    pub const WEPT: PassageRef = PassageRef { book: 43, chapter: 11, verse: 35 };

    /// Six translations of two verses each, and one only the KJV has.
    pub fn six(dir: &Path) -> RealBible {
        let text = |c: &str| TranslationText {
            code: code(c),
            title: format!("{c} Bible"),
            native_title: None,
            language: "en".into(),
            license: "test".into(),
            public_domain: true,
            books: rhema_core::canon::BOOKS.iter().map(|b| (format!("{c} {}", b.english), b.usfm.to_owned())).collect(),
            verses: [(43, 11, 35, wept(c)), (43, 11, 36, format!("{c} Behold how he loved him!"))]
                .into_iter()
                .chain((c == "KJV").then(|| (43, 11, 37, "only here".to_owned())))
                .collect(),
            inputs: Default::default(),
        };
        let texts = CODES.map(text);
        let path = dir.join("bible.sqlite3");
        write_db(&path, &texts, &[], &manifest("test", String::new(), &texts, None)).unwrap();
        RealBible::open(&path, None).unwrap()
    }

    fn resident(b: &RealBible) -> Vec<&str> {
        CODES.into_iter().filter(|c| b.shelf.held().store.is_resident(&code(c))).collect()
    }

    /// Waits until nothing is being loaded.
    fn settle(b: &RealBible) {
        let start = Instant::now();
        while !b.shelf.held().coming.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(10), "still loading");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn every_verse_is_right(b: &RealBible) {
        for c in CODES {
            assert_eq!(b.text(&code(c), WEPT).as_deref(), Some(&*wept(c)));
            let last = PassageRef { verse: 37, ..WEPT };
            assert_eq!(b.text(&code(c), last).as_deref(), (c == "KJV").then_some("only here"), "never another translation's text");
            assert_eq!(b.book_name(&code(c), 43), format!("{c} John"));
        }
        assert_eq!(b.text(&code("WEB"), WEPT), None, "not installed");
    }

    #[test]
    fn every_translation_answers_though_few_are_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let b = six(dir.path());
        assert_eq!(resident(&b), ["KJV"]);
        every_verse_is_right(&b);
        assert_eq!(resident(&b), ["KJV"], "looking does not load");
        for (i, primary) in CODES.iter().enumerate() {
            let second = CODES[(i + 1) % CODES.len()];
            b.in_use(&code(primary), Some(&code(second)));
            // While they load, and once they have.
            every_verse_is_right(&b);
            settle(&b);
            every_verse_is_right(&b);
            let here = resident(&b);
            assert!(here.contains(primary) && here.contains(&second), "{here:?}");
            assert!(here.len() <= 2 + rhema_bible::DEFAULT_LRU, "{here:?}");
        }
        // One that is not installed is not looked for.
        b.in_use(&code("WEB"), None);
        assert!(b.shelf.held().coming.is_empty());
    }

    #[test]
    fn a_new_bible_has_the_translations_in_use_in_memory_from_the_start() {
        let (old, new) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let live = LiveBible::new(six(old.path()));
        live.in_use(&code("NIV"), Some(&code("OYCB")));
        live.replace(six(new.path()));
        let here = resident(&live.now()).join(" ");
        assert!(here.contains("NIV") && here.contains("OYCB"), "{here}");
        every_verse_is_right(&live.now());
    }

    #[test]
    fn the_real_bible_reads_the_same_from_the_file_and_from_memory() {
        let Some(found) = locate(None, None) else {
            eprintln!("skipped: the Bible is not here");
            return;
        };
        let b = RealBible::open(&found.bible, None).unwrap();
        // Every seventh verse; whole chapters have their omitted verses in them.
        for c in &b.order {
            let t = b.shelf.file().load_translation(c).unwrap();
            let all = (1..=66).flat_map(|book| (1..=t.chapter_count(book)).map(move |ch| (book, ch)));
            let places = all.flat_map(|(book, chapter)| (1..=b.max_verse(book, chapter).unwrap() + 1).map(move |verse| PassageRef { book, chapter, verse }));
            for at in places.step_by(7).chain([PassageRef { book: 40, chapter: 17, verse: 21 }]) {
                assert_eq!(b.shelf.file().text(c, at).unwrap(), t.text(at), "{c} {at:?}");
            }
        }
    }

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
