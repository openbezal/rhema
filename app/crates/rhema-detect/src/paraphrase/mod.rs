//! Finding verses that are quoted or retold without a reference (DET-60 – DET-66). The searches
//! live behind [`PassageSearch`] (words, and meaning when the model is there). This module asks both,
//! weighs every verse they bring back against what was said, and keeps the best one if it is good
//! enough to show.

mod weigh;

use std::collections::HashMap;
use std::sync::Arc;

use rhema_core::stopwords::is_stop_word;
use rhema_core::{PassageRef, SessionRev, TranslationCode, VerseLookup};

use crate::detector::RunId;
use crate::text;
pub use weigh::Rarity;
use weigh::{Fit, Said, words};

/// Paraphrases never auto-act (DET-66).
pub const CONFIDENCE_CAP: f32 = 0.79;
/// Self-check threshold (DET-63).
pub const SELF_CHECK_COSINE: f32 = 0.98;

/// What a verse needs before it is shown (DET-64). Measured on whole sermons: chosen on some,
/// checked on others that were kept apart.
struct Bar {
    /// Words heard, this phrase with the one before it.
    words: usize,
    /// Words in a row that match.
    run: u16,
    /// Weight of the words shared.
    shared: f32,
    /// The least total score.
    score: f32,
    /// How much the shared words count beside the heaviest run.
    shared_part: f32,
}
const WITH_MEANING: Bar = Bar { words: 9, run: 3, shared: 12.0, score: 26.5, shared_part: 0.15 };
/// Without the model, words have to say it all.
const WORDS_ONLY: Bar = Bar { words: 9, run: 3, shared: 12.0, score: 26.0, shared_part: 0.5 };
/// Closeness in meaning counts from here, and this much.
const MEANING_FROM: f32 = 0.416;
const MEANING_PART: f32 = 62.0;
/// A whole verse needs no more than this for each of its words: "Jesus wept" counts, "and the LORD
/// said to Moses" does not.
const WHOLE_VERSE_PER_WORD: f32 = 2.5;

/// A verse being read fits this much of what the other one does: speech is misheard here and there.
const READ_ENOUGH: f32 = 0.7;
/// Verses in Psalm 119.
const LONGEST_CHAPTER: u16 = 176;

/// Verses taken from the word search and from each meaning search.
const WORD_HITS: usize = 30;
const MEANING_HITS: usize = 8;
/// A phrase is searched by meaning when it has this many words.
const MEANING_WORDS: std::ops::RangeInclusive<usize> = 4..=60;

/// FTS tier (DET-61).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FtsTier {
    /// The whole utterance as an exact phrase.
    Phrase,
    /// All terms (≤ 12, len ≥ 2, stop words removed).
    And,
    /// Any term (≤ 10, len ≥ 3).
    Or,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FtsQuery {
    pub tier: FtsTier,
    pub terms: Vec<String>,
}

/// One FTS hit. Lower `bm25` is better (SQLite convention).
#[derive(Clone, Debug, PartialEq)]
pub struct FtsHit {
    pub verse: PassageRef,
    pub translation: TranslationCode,
    pub bm25: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorHit {
    pub verse: PassageRef,
    pub cosine: f32,
}

/// The search seam. Implementations run on their own worker with a read-only connection (DET-06).
pub trait PassageSearch: Send + Sync {
    /// FTS5 BM25 over all installed translations of the speech language, grouped per verse with
    /// `MIN(bm25)` before `LIMIT` (`TRANSLATION_FANOUT` 10), best first.
    fn fts(&self, query: &FtsQuery, limit: usize) -> Vec<FtsHit>;
    /// Nearest verses by cosine, best first; `None` when no model or index is loaded.
    fn nearest(&self, text: &str, k: usize) -> Option<Vec<VectorHit>>;
    /// The translations a verse is compared with, in the language being spoken.
    fn translations(&self) -> &[TranslationCode];
    /// How rare each word is in the Bible.
    fn rarity(&self) -> &Rarity;
    /// Loads whatever is slow to load. Called once on the search's own thread.
    fn prepare(&self) {}
}

/// Longest query considered: a quotation fits; a 10 000-word fragment does not stall the worker.
pub const MAX_QUERY_WORDS: usize = 64;

/// The utterance's words, keeping the last [`MAX_QUERY_WORDS`].
fn query_words(utterance: &str) -> Vec<String> {
    let mut w = text::words(utterance);
    if w.len() > MAX_QUERY_WORDS {
        w.drain(..w.len() - MAX_QUERY_WORDS);
    }
    w
}

/// The three tier queries for an utterance (DET-61).
pub fn tier_queries(utterance: &str) -> Vec<FtsQuery> {
    let words = query_words(utterance);
    let mut out = Vec::new();
    if !words.is_empty() {
        out.push(FtsQuery {
            tier: FtsTier::Phrase,
            terms: words.clone(),
        });
    }
    let mut and: Vec<String> = Vec::new();
    for w in words
        .iter()
        .filter(|w| w.chars().count() >= 2 && !is_stop_word(w))
    {
        if !and.contains(w) && and.len() < 12 {
            and.push(w.clone());
        }
    }
    if !and.is_empty() {
        out.push(FtsQuery {
            tier: FtsTier::And,
            terms: and.clone(),
        });
    }
    let or: Vec<String> = and
        .iter()
        .filter(|w| w.chars().count() >= 3)
        .take(10)
        .cloned()
        .collect();
    if !or.is_empty() {
        out.push(FtsQuery {
            tier: FtsTier::Or,
            terms: or,
        });
    }
    out
}

/// Verses the word search brings back, better tiers first. Later tiers run only when short.
fn by_words(search: &dyn PassageSearch, utterance: &str) -> Vec<PassageRef> {
    let mut out: Vec<PassageRef> = Vec::new();
    for q in tier_queries(utterance) {
        if out.len() >= WORD_HITS {
            break;
        }
        for h in search.fts(&q, WORD_HITS) {
            if !out.contains(&h.verse) {
                out.push(h.verse);
            }
        }
    }
    out.truncate(WORD_HITS);
    out
}

/// How a paraphrase score was obtained (DET-65). Matches by words alone carry no number.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScoreKind {
    /// Keyword match only; never shown as a percentage.
    Keyword,
    /// Found by meaning too.
    Cosine { cosine: f32 },
}

/// Why a paraphrase card is shown (DET-64). No reason, no card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// The whole verse was heard.
    ExactVerse,
    /// Consecutive words of the verse, in order.
    Phrase { n: u16 },
    /// Telling words shared with the verse, more than there are in a row.
    KeyTerms { n: u16 },
}

/// A paraphrase suggestion. Never auto-presented or auto-queued (DET-66).
#[derive(Clone, Debug, PartialEq)]
pub struct ParaphraseCard {
    pub verse: PassageRef,
    pub translation: TranslationCode,
    pub text: Arc<str>,
    pub reason: Reason,
    pub score: ScoreKind,
    pub confidence: f32,
}

/// A paraphrase search request produced by the actor for its search worker.
#[derive(Clone, Debug, PartialEq)]
pub struct ParaphraseJob {
    /// The revision the job was made under (DET-02): the search worker tags its cards with these
    /// so a result that lands after New session or a transcription restart is dropped.
    pub session: SessionRev,
    pub run: RunId,
    pub utterance: u64,
    pub text: String,
    /// The phrase just before it: a quotation is often split in two.
    pub before: String,
    pub primary: TranslationCode,
    /// Verses already carried by a direct card (direct wins, DET-70).
    pub exclude: Vec<PassageRef>,
    /// Chapters open just now. The preacher is explaining them, so they are not suggested again.
    pub open: Vec<(u8, u16)>,
}

/// Why `fit` is good enough to show, with its score.
fn judge(fit: &Fit, heard: usize, verse_words: usize, cosine: Option<f32>, bar: &Bar) -> Option<(f32, Reason)> {
    let score = fit.run + bar.shared_part * fit.shared + MEANING_PART * (cosine.unwrap_or(0.0) - MEANING_FROM).max(0.0);
    if fit.whole && verse_words >= 2 && fit.run >= WHOLE_VERSE_PER_WORD * verse_words as f32 {
        return Some((score, Reason::ExactVerse));
    }
    let enough = heard >= bar.words && fit.run_words >= bar.run && fit.shared >= bar.shared && score >= bar.score;
    enough.then_some((
        score,
        if fit.terms > fit.run_words { Reason::KeyTerms { n: fit.terms } } else { Reason::Phrase { n: fit.run_words } },
    ))
}

fn confidence(reason: Reason) -> f32 {
    let c: f32 = match reason {
        Reason::ExactVerse => 0.79,
        Reason::Phrase { n } => 0.65 + 0.02 * f32::from(n.min(7)),
        Reason::KeyTerms { .. } => 0.60,
    };
    c.min(CONFIDENCE_CAP)
}

/// Is an open chapter being read out? Its words fit what was said about as well as `found` does,
/// so `found` only has the same wording ("the windows of heaven") (DET-64).
fn being_read(job: &ParaphraseJob, said: &[Said], found: PassageRef, search: &dyn PassageSearch, bible: &dyn VerseLookup) -> bool {
    let best = |verse: PassageRef, s: &Said| {
        search
            .translations()
            .iter()
            .filter_map(|t| bible.text(t, verse))
            .map(|text| s.fit(&words(&text)))
            .map(|fit| fit.run + fit.shared)
            .fold(0.0, f32::max)
    };
    // What was just said decides. The phrase before it may be the end of a reading.
    let heard = said.iter().find(|s| best(found, s) > 0.0);
    heard.is_some_and(|s| {
        let needed = best(found, s) * READ_ENOUGH;
        let mut verses = job.open.iter().flat_map(|&(book, chapter)| (1..=LONGEST_CHAPTER).filter_map(move |verse| PassageRef::new(book, chapter, verse)));
        verses.any(|verse| best(verse, s) >= needed)
    })
}

/// Run a paraphrase job: the best verse for what was said, if any is good enough.
pub fn run(job: &ParaphraseJob, search: &dyn PassageSearch, bible: &dyn VerseLookup) -> Option<ParaphraseCard> {
    let rarity = search.rarity();
    let joined = format!("{} {}", job.before, job.text);
    let phrases = if job.before.is_empty() { vec![job.text.as_str()] } else { vec![job.text.as_str(), joined.as_str()] };
    let mut near: Vec<HashMap<PassageRef, f32>> = Vec::new();
    let mut has_meaning = false;
    let mut candidates = by_words(search, &job.text);
    let mut said = Vec::new();
    for text in phrases {
        let s = Said::new(text, MAX_QUERY_WORDS, rarity);
        let hits = if MEANING_WORDS.contains(&s.len()) { search.nearest(text, MEANING_HITS) } else { Some(Vec::new()) };
        has_meaning |= hits.as_ref().is_some_and(|h| !h.is_empty());
        let hits = hits.unwrap_or_default();
        candidates.extend(hits.iter().map(|h| h.verse));
        near.push(hits.into_iter().map(|h| (h.verse, h.cosine)).collect());
        said.push(s);
    }
    candidates.sort_unstable();
    candidates.dedup();
    let bar = if has_meaning { &WITH_MEANING } else { &WORDS_ONLY };

    let mut best: Option<(f32, PassageRef, Reason, Option<f32>)> = None;
    for verse in candidates {
        if job.exclude.contains(&verse) || job.open.contains(&(verse.book, verse.chapter)) {
            continue;
        }
        for text in search.translations().iter().filter_map(|t| bible.text(t, verse)) {
            let wording = words(&text);
            for (s, near) in said.iter().zip(&near) {
                let cosine = near.get(&verse).copied();
                if let Some((score, reason)) = judge(&s.fit(&wording), s.len(), wording.len(), cosine, bar)
                    && best.as_ref().is_none_or(|b| score > b.0)
                {
                    best = Some((score, verse, reason, cosine));
                }
            }
        }
    }
    let (_, verse, reason, cosine) = best?;
    if being_read(job, &said, verse, search, bible) {
        return None;
    }
    Some(ParaphraseCard {
        verse,
        translation: job.primary.clone(),
        // DET-52: verified primary text or no card.
        text: bible.text(&job.primary, verse)?,
        reason,
        score: cosine.map_or(ScoreKind::Keyword, |cosine| ScoreKind::Cosine { cosine }),
        confidence: confidence(reason),
    })
}

/// DET-63 self-check: John 3:16 in `code` must return itself first with cosine ≥ 0.98.
/// `Ok(cosine)` when the check passes; `Err(reason)` disables vector search.
pub fn self_check(
    search: &dyn PassageSearch,
    bible: &dyn VerseLookup,
    code: &TranslationCode,
) -> Result<f32, String> {
    let john = PassageRef {
        book: 43,
        chapter: 3,
        verse: 16,
    };
    let text = bible
        .text(code, john)
        .ok_or_else(|| format!("John 3:16 is missing from {code}"))?;
    let hits = search
        .nearest(&text, 5)
        .ok_or_else(|| "no embedding model loaded".to_owned())?;
    match hits.first() {
        Some(h) if h.verse == john && h.cosine >= SELF_CHECK_COSINE => Ok(h.cosine),
        Some(h) => Err(format!("top hit {:?} cosine {:.3}", h.verse, h.cosine)),
        None => Err("no vector hits".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_words_keep_negations_and_modals() {
        let q = tier_queries("thou shalt not kill");
        let and = q.iter().find(|q| q.tier == FtsTier::And).unwrap();
        assert_eq!(and.terms, vec!["thou", "shalt", "not", "kill"]);
        let q = tier_queries("all have sinned and come short of the glory of God");
        let and = q.iter().find(|q| q.tier == FtsTier::And).unwrap();
        assert!(and.terms.contains(&"all".to_owned()));
        assert!(!and.terms.contains(&"of".to_owned()));
    }

    #[test]
    fn scripture_adverbs_are_never_stop_words() {
        // DET-61 / DATA-23: then, now, up, out, there, here stay in the query.
        let q = tier_queries("then he went up out of there and now he is here");
        let and = q.iter().find(|q| q.tier == FtsTier::And).unwrap();
        for w in ["then", "now", "up", "out", "there", "here"] {
            assert!(and.terms.contains(&w.to_owned()), "{w} was dropped");
        }
    }
}
