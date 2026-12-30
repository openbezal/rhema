//! Finding quoted verses: `rhema-bible`'s keyword search behind the detector's [`PassageSearch`],
//! run on a thread and database connection of its own (DET-06). Meaning search comes later.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use rhema_bible::{BibleDb, Tier};
use rhema_core::{CardIn, Passage, Score, TranslationCode};
use rhema_detect::paraphrase::{self, ParaphraseCard, ParaphraseJob, ScoreKind};
use rhema_detect::{FtsHit, FtsQuery, FtsTier, PassageSearch, VectorHit, text};

use super::{Bible, Desk, desk, wording};

/// Sentences waiting to be searched; beyond this the search is too far behind to be useful.
const QUEUE: usize = 8;

pub struct BibleSearch {
    /// Only the search thread uses it; the lock is there because the trait asks for `Sync`.
    db: Mutex<BibleDb>,
    translations: Vec<TranslationCode>,
}

impl BibleSearch {
    /// Searches every English translation (the language being transcribed), or all without one.
    pub fn new(db: BibleDb) -> Self {
        let mut translations = db.catalog().codes_for_language("en");
        if translations.is_empty() {
            translations = db.catalog().translations.iter().map(|t| t.code.clone()).collect();
        }
        Self { db: Mutex::new(db), translations }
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

    fn nearest(&self, _text: &str, _k: usize) -> Option<Vec<VectorHit>> {
        None
    }
}

pub fn spawn(search: Box<dyn PassageSearch>, bible: Bible, handle: Desk) -> flume::Sender<ParaphraseJob> {
    let (tx, rx) = flume::bounded::<ParaphraseJob>(QUEUE);
    let spawned = std::thread::Builder::new().name("rhema-search".into()).spawn(move || {
        for job in rx {
            let found = catch_unwind(AssertUnwindSafe(|| paraphrase::run(&job, &*search, &*bible)));
            let Ok(found) = found else {
                tracing::error!(target: "detect", "paraphrase search failed on one sentence");
                continue;
            };
            if found.is_empty() {
                continue;
            }
            let (run, session) = (job.run, job.session);
            let batch = found.into_iter().map(|c| card(c, &job.text)).collect();
            handle.update(move |s, _| desk::paraphrases(s, run, session, batch));
        }
    });
    if let Err(e) = spawned {
        tracing::error!(target: "detect", "could not start paraphrase search: {e}");
    }
    tx
}

fn card(c: ParaphraseCard, said: &str) -> CardIn {
    let score = match c.score {
        ScoreKind::Cosine { cosine } | ScoreKind::Hybrid { cosine: Some(cosine), .. } => {
            Score::Confidence(desk::thousandths(cosine))
        }
        ScoreKind::Keyword | ScoreKind::Hybrid { cosine: None, .. } => Score::Keyword,
    };
    CardIn {
        passage: Passage::verse(c.verse),
        score,
        heard: (text::words(said) != text::words(&c.text)).then(|| said.trim().into()),
        reason: Some(wording::reason(c.reason).into()),
    }
}
