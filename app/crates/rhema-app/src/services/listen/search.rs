//! Finding quoted and retold verses: `rhema-bible`'s word search and `rhema-meaning`'s search by
//! meaning behind the detector's [`PassageSearch`], run on a thread and database connection of its
//! own (DET-06).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use rhema_bible::{BibleDb, Tier};
use rhema_core::{CardIn, Passage, PassageRef, Score, TranslationCode};
use rhema_detect::paraphrase::{self, ParaphraseCard, ParaphraseJob};
use rhema_detect::{FtsHit, FtsQuery, FtsTier, PassageSearch, Rarity, VectorHit, text};
use rhema_meaning::Meaning;

use super::{Bible, Desk, desk, wording};

/// Sentences waiting to be searched; beyond this the search is too far behind to be useful.
const QUEUE: usize = 8;
/// How rare a word is comes from an old wording and a modern one.
const RARITY_FROM: [&str; 2] = ["KJV", "NIV"];

/// Where search by meaning finds its files.
#[derive(Clone, Debug)]
pub struct MeaningFiles {
    pub model: PathBuf,
    pub index: PathBuf,
}

pub struct BibleSearch {
    /// Only the search thread uses it; the lock is there because the trait asks for `Sync`.
    db: Mutex<BibleDb>,
    translations: Vec<TranslationCode>,
    files: Option<MeaningFiles>,
    rarity: OnceLock<Rarity>,
    /// `None` inside when it is missing or did not fit: words alone still work.
    meaning: OnceLock<Option<Meaning>>,
}

impl BibleSearch {
    /// Searches every English translation (the language being transcribed), or all without one.
    pub fn new(db: BibleDb, files: Option<MeaningFiles>) -> Self {
        let mut translations = db.catalog().codes_for_language("en");
        if translations.is_empty() {
            translations = db.catalog().translations.iter().map(|t| t.code.clone()).collect();
        }
        Self { db: Mutex::new(db), translations, files, rarity: OnceLock::new(), meaning: OnceLock::new() }
    }

    fn load_rarity(&self) -> Rarity {
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let mut from: Vec<&TranslationCode> =
            self.translations.iter().filter(|c| RARITY_FROM.contains(&c.as_str())).collect();
        if from.is_empty() {
            from.extend(self.translations.first());
        }
        let mut texts = Vec::new();
        for code in from {
            match db.load_translation(code) {
                Ok(t) => texts.push(t),
                Err(e) => tracing::warn!(target: "detect", "cannot weigh the words of {code}: {e}"),
            }
        }
        Rarity::new(texts.iter().flat_map(|t| t.texts()))
    }

    fn load_meaning(&self) -> Option<Meaning> {
        let Some(files) = &self.files else {
            tracing::warn!(target: "detect", "verses are found by words only: the model or its index is not here");
            return None;
        };
        let start = Instant::now();
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        let opened = Meaning::open(&files.model, &files.index, db.manifest()).and_then(|m| {
            let john = db.text(&TranslationCode::new("KJV").expect("a valid code"), PassageRef { book: 43, chapter: 3, verse: 16 })?;
            m.check(john.as_deref().unwrap_or_default())?;
            Ok(m)
        });
        match opened {
            Ok(m) => {
                tracing::info!(target: "detect", "search by meaning is ready ({} ms)", start.elapsed().as_millis());
                Some(m)
            }
            Err(e) => {
                tracing::error!(target: "detect", "verses are found by words only: {e}");
                None
            }
        }
    }
}

impl PassageSearch for BibleSearch {
    fn fts(&self, query: &FtsQuery, limit: usize) -> Vec<FtsHit> {
        let tier = match query.tier {
            FtsTier::Phrase => Tier::Phrase,
            FtsTier::And => Tier::All,
            FtsTier::Or => Tier::Any,
        };
        let db = self.db.lock().unwrap_or_else(PoisonError::into_inner);
        match db.search_terms(tier, &query.terms, &self.translations, limit) {
            Ok(hits) => hits
                .into_iter()
                .map(|h| FtsHit { verse: h.verse.passage, translation: h.verse.translation, bm25: h.score })
                .collect(),
            Err(e) => {
                tracing::warn!(target: "detect", "paraphrase search failed: {e}");
                Vec::new()
            }
        }
    }

    fn nearest(&self, text: &str, k: usize) -> Option<Vec<VectorHit>> {
        let meaning = self.meaning.get_or_init(|| self.load_meaning()).as_ref()?;
        let near = meaning.nearest(text, k);
        Some(near.into_iter().map(|n| VectorHit { verse: n.verse, cosine: n.cosine }).collect())
    }

    fn translations(&self) -> &[TranslationCode] {
        &self.translations
    }

    fn rarity(&self) -> &Rarity {
        self.rarity.get_or_init(|| self.load_rarity())
    }

    fn prepare(&self) {
        self.rarity();
        self.meaning.get_or_init(|| self.load_meaning());
    }
}

pub type Search = Box<dyn PassageSearch>;

/// What the search thread is told besides sentences.
pub enum Order {
    /// Listening begins: sentences will follow. Until then the search takes next to no memory.
    GetReady,
    /// Search with this from now on.
    Use(Search),
}

pub fn spawn(mut search: Search, orders: flume::Receiver<Order>, bible: Bible, handle: Desk) -> flume::Sender<ParaphraseJob> {
    let (tx, rx) = flume::bounded::<ParaphraseJob>(QUEUE);
    let spawned = std::thread::Builder::new().name("rhema-search".into()).spawn(move || {
        let prepare = |search: &Search| {
            if catch_unwind(AssertUnwindSafe(|| search.prepare())).is_err() {
                tracing::error!(target: "detect", "the verse search could not get ready");
            }
        };
        enum Next {
            Job(Option<ParaphraseJob>),
            Do(Order),
            Alone,
        }
        // Whether the search has been needed yet.
        let mut ready = false;
        let mut alone = false;
        loop {
            let jobs = flume::Selector::new().recv(&rx, |j| Next::Job(j.ok()));
            let next = if alone { jobs.wait() } else { jobs.recv(&orders, |o| o.map_or(Next::Alone, Next::Do)).wait() };
            let job = match next {
                Next::Job(Some(job)) => job,
                Next::Job(None) => return,
                Next::Alone => {
                    alone = true;
                    continue;
                }
                Next::Do(Order::GetReady) => {
                    if !ready {
                        prepare(&search);
                    }
                    ready = true;
                    continue;
                }
                Next::Do(Order::Use(s)) => {
                    search = s;
                    if ready {
                        prepare(&search);
                    }
                    continue;
                }
            };
            // The first sentence makes it ready if nobody asked before, as after songs.
            ready = true;
            let found = catch_unwind(AssertUnwindSafe(|| paraphrase::run(&job, &*search, &*bible)));
            let Ok(found) = found else {
                tracing::error!(target: "detect", "paraphrase search failed on one sentence");
                continue;
            };
            let Some(found) = found else { continue };
            let (run, session) = (job.run, job.session);
            let batch = vec![card(found, &job.text)];
            handle.update(move |s, _| desk::paraphrases(s, run, session, batch));
        }
    });
    if let Err(e) = spawned {
        tracing::error!(target: "detect", "could not start paraphrase search: {e}");
    }
    tx
}

fn card(c: ParaphraseCard, said: &str) -> CardIn {
    CardIn {
        passage: Passage::verse(c.verse),
        // Closeness in meaning is not how sure we are: a right verse is often near 0.5 (DET-65).
        score: Score::Keyword,
        heard: (text::words(said) != text::words(&c.text)).then(|| said.trim().into()),
        reason: Some(wording::reason(c.reason).into()),
    }
}
