//! Paraphrase (quotation) detection (DET-60 – DET-66). The search itself lives behind
//! [`PassageSearch`] (FTS5 tiers + optional embeddings, implemented by the Bible crate); this module
//! builds the tiered queries, fuses with RRF, assigns reasons and honest score kinds.

use std::collections::HashMap;
use std::sync::Arc;

use rhema_core::{PassageRef, SessionRev, TranslationCode, VerseLookup};

use crate::detector::RunId;
use crate::text;

/// RRF constant (§3).
pub const RRF_K: f32 = 60.0;
/// Vector hits below this cosine are dropped (DET-62).
pub const COSINE_FLOOR: f32 = 0.40;
/// Key-terms reason needs this cosine when embeddings are on (DET-64).
pub const KEY_TERMS_COSINE: f32 = 0.55;
/// Phrase matches rank above any RRF sum: `PHRASE_BASE − 0.1·fts_rank` (DET-62).
pub const PHRASE_BASE: f32 = 10.0;
/// Paraphrases never auto-act (DET-66).
pub const CONFIDENCE_CAP: f32 = 0.79;
/// Self-check threshold (DET-63).
pub const SELF_CHECK_COSINE: f32 = 0.98;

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
    /// Nearest verses by cosine, best first; `None` when no embedding model/index is loaded.
    /// Query and documents must use the same model file and the same (empty) prefix.
    fn nearest(&self, text: &str, k: usize) -> Option<Vec<VectorHit>>;
}

/// Words that are never FTS stop words: negations, "all", question words, modals, scripture
/// adverbs (DET-61, fix #115).
const KEEP: &[&str] = &[
    "not",
    "no",
    "nor",
    "never",
    "none",
    "all",
    "who",
    "what",
    "when",
    "where",
    "why",
    "how",
    "which",
    "shall",
    "shalt",
    "will",
    "wilt",
    "may",
    "might",
    "must",
    "can",
    "could",
    "should",
    "would",
    "thus",
    "therefore",
    "verily",
    "behold",
];

const STOP: &[&str] = &[
    "a", "an", "the", "and", "or", "of", "to", "in", "on", "at", "for", "with", "is", "are", "was",
    "were", "be", "been", "am", "i", "you", "he", "she", "it", "we", "they", "me", "him", "her",
    "us", "them", "my", "your", "his", "its", "our", "their", "this", "that", "these", "those",
    "so", "as", "by", "from", "about", "into", "over", "than", "just", "do", "does", "did", "have",
    "has", "had", "um", "uh", "okay", "yeah", "going", "gonna", "very", "really", "today",
    "morning", "get", "got", "let", "let's",
];

fn is_stop(w: &str) -> bool {
    !KEEP.contains(&w) && STOP.contains(&w)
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
        .filter(|w| w.chars().count() >= 2 && !is_stop(w))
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

/// An FTS result with its tier and 0-based rank in the merged FTS list.
#[derive(Clone, Debug, PartialEq)]
pub struct RankedFts {
    pub verse: PassageRef,
    pub translation: TranslationCode,
    pub tier: FtsTier,
}

/// Run the tiers until `limit` unique verses (later tiers only when short).
pub fn run_tiers(search: &dyn PassageSearch, utterance: &str, limit: usize) -> Vec<RankedFts> {
    let mut out: Vec<RankedFts> = Vec::new();
    for q in tier_queries(utterance) {
        if out.len() >= limit {
            break;
        }
        for h in search.fts(&q, limit * 4) {
            if !out.iter().any(|r| r.verse == h.verse) {
                out.push(RankedFts {
                    verse: h.verse,
                    translation: h.translation,
                    tier: q.tier,
                });
            }
        }
    }
    out
}

/// How a paraphrase score was obtained (DET-65). FTS-only hits carry no number.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScoreKind {
    /// Keyword match only; never shown as a percentage.
    Keyword,
    /// Vector similarity only.
    Cosine { cosine: f32 },
    /// RRF fusion of FTS and vector ranks.
    Hybrid { rrf: f32, cosine: Option<f32> },
}

/// A fused candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Fused {
    pub verse: PassageRef,
    pub translation: Option<TranslationCode>,
    /// Sort key: phrase priority or RRF sum.
    pub score: f32,
    pub tier: Option<FtsTier>,
    pub cosine: Option<f32>,
    pub kind: ScoreKind,
}

/// DET-62 fusion. `fts` is the merged tier list (best first); `vector` is `None` when embeddings
/// are absent (FTS-only with phrase priority is the designed mode).
pub fn fuse(fts: &[RankedFts], vector: Option<&[VectorHit]>, limit: usize) -> Vec<Fused> {
    let mut by: HashMap<PassageRef, Fused> = HashMap::new();
    let mut order: Vec<PassageRef> = Vec::new();
    for (rank, f) in fts.iter().enumerate() {
        let score = if f.tier == FtsTier::Phrase {
            PHRASE_BASE - 0.1 * rank as f32
        } else {
            1.0 / (RRF_K + (rank + 1) as f32)
        };
        order.push(f.verse);
        by.insert(
            f.verse,
            Fused {
                verse: f.verse,
                translation: Some(f.translation.clone()),
                score,
                tier: Some(f.tier),
                cosine: None,
                kind: ScoreKind::Keyword,
            },
        );
    }
    if let Some(vec) = vector {
        let kept = vec.iter().filter(|v| v.cosine >= COSINE_FLOOR);
        for (rank, v) in kept.enumerate() {
            let rrf = 1.0 / (RRF_K + (rank + 1) as f32);
            match by.get_mut(&v.verse) {
                Some(f) => {
                    f.cosine = Some(v.cosine);
                    if f.tier != Some(FtsTier::Phrase) {
                        f.score += rrf;
                    }
                }
                None => {
                    order.push(v.verse);
                    by.insert(
                        v.verse,
                        Fused {
                            verse: v.verse,
                            translation: None,
                            score: rrf,
                            tier: None,
                            cosine: Some(v.cosine),
                            kind: ScoreKind::Keyword,
                        },
                    );
                }
            }
        }
        for f in by.values_mut() {
            f.kind = match (f.tier, f.cosine) {
                (None, Some(c)) => ScoreKind::Cosine { cosine: c },
                (Some(_), c) => ScoreKind::Hybrid {
                    rrf: f.score,
                    cosine: c,
                },
                (None, None) => ScoreKind::Keyword,
            };
        }
    }
    let mut out: Vec<Fused> = order.into_iter().filter_map(|v| by.remove(&v)).collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out.truncate(limit);
    out
}

/// Why a paraphrase card is shown (DET-64). No reason, no card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// The whole verse was heard.
    ExactVerse,
    /// ≥ 4 consecutive words of the verse, in order.
    Phrase { n: u16 },
    /// AND tier with ≥ 3 non-stop terms (plus cosine ≥ 0.55 with embeddings).
    KeyTerms { n: u16 },
    /// The verse is in the chapter reading mode has loaded.
    PassageBeingRead,
    /// "the Bible says", "it is written", "scripture says" in the utterance.
    Introduced,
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
    pub primary: TranslationCode,
    /// Verses already carried by a direct card (direct wins, DET-70).
    pub exclude: Vec<PassageRef>,
    /// (book, chapter) loaded by reading mode.
    pub reading: Option<(u8, u16)>,
    pub limit: usize,
}

fn longest_run(query: &[String], verse: &[String]) -> usize {
    let mut best = 0;
    for i in 0..query.len() {
        for j in 0..verse.len() {
            let mut k = 0;
            while i + k < query.len() && j + k < verse.len() && query[i + k] == verse[j + k] {
                k += 1;
            }
            best = best.max(k);
        }
    }
    best
}

fn introduced(words: &[String]) -> bool {
    const P: &[&[&str]] = &[
        &["the", "bible", "says"],
        &["it", "is", "written"],
        &["scripture", "says"],
        &["the", "word", "says"],
    ];
    P.iter().any(|p| crate::commands::contains_seq(words, p))
}

fn reason_for(
    f: &Fused,
    query: &[String],
    verse_text: &str,
    job: &ParaphraseJob,
    embeddings: bool,
    intro: bool,
) -> Option<Reason> {
    let verse = text::words(verse_text);
    let run = longest_run(query, &verse);
    if !verse.is_empty() && run == verse.len() {
        return Some(Reason::ExactVerse);
    }
    if run >= 4 {
        return Some(Reason::Phrase { n: run as u16 });
    }
    if matches!(f.tier, Some(FtsTier::And | FtsTier::Phrase)) {
        let terms: Vec<&String> = query
            .iter()
            .filter(|w| w.chars().count() >= 2 && !is_stop(w))
            .collect();
        let n = terms.iter().filter(|t| verse.contains(t)).count();
        let cosine_ok = !embeddings || f.cosine.is_some_and(|c| c >= KEY_TERMS_COSINE);
        if n >= 3 && cosine_ok {
            return Some(Reason::KeyTerms { n: n as u16 });
        }
    }
    // In the chapter being read: still needs two shared content terms (counting is not reading).
    let shared = query
        .iter()
        .filter(|w| w.chars().count() >= 3 && !is_stop(w) && verse.contains(w))
        .count();
    if job.reading == Some((f.verse.book, f.verse.chapter)) && shared >= 2 {
        return Some(Reason::PassageBeingRead);
    }
    intro.then_some(Reason::Introduced)
}

fn confidence(reason: Reason) -> f32 {
    let c: f32 = match reason {
        Reason::ExactVerse => 0.79,
        Reason::Phrase { n } => 0.65 + 0.02 * f32::from(n.min(7)),
        Reason::KeyTerms { .. } => 0.60,
        Reason::PassageBeingRead => 0.55,
        Reason::Introduced => 0.50,
    };
    c.min(CONFIDENCE_CAP)
}

/// Run a paraphrase job: tiers, fusion, reasons, verified primary text.
pub fn run(
    job: &ParaphraseJob,
    search: &dyn PassageSearch,
    bible: &dyn VerseLookup,
) -> Vec<ParaphraseCard> {
    let depth = (3 * job.limit).max(30);
    let fts = run_tiers(search, &job.text, depth);
    let vector = search.nearest(&job.text, depth);
    let embeddings = vector.is_some();
    let fused = fuse(&fts, vector.as_deref(), depth);
    let query = query_words(&job.text);
    let intro = introduced(&query);
    let mut out = Vec::new();
    for f in fused {
        if out.len() >= job.limit {
            break;
        }
        if job.exclude.contains(&f.verse) {
            continue;
        }
        // DET-52: verified primary text or no card.
        let Some(primary_text) = bible.text(&job.primary, f.verse) else {
            continue;
        };
        let match_text = f
            .translation
            .as_ref()
            .and_then(|t| bible.text(t, f.verse))
            .unwrap_or_else(|| primary_text.clone());
        let Some(reason) = reason_for(&f, &query, &match_text, job, embeddings, intro) else {
            continue;
        };
        out.push(ParaphraseCard {
            verse: f.verse,
            translation: job.primary.clone(),
            text: primary_text,
            reason,
            score: f.kind,
            confidence: confidence(reason),
        });
    }
    out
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

    fn r(b: u8, c: u16, v: u16) -> PassageRef {
        PassageRef {
            book: b,
            chapter: c,
            verse: v,
        }
    }
    fn kjv() -> TranslationCode {
        TranslationCode::new("KJV").unwrap()
    }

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

    #[test]
    fn rrf_and_phrase_priority() {
        let fts = vec![
            RankedFts {
                verse: r(1, 1, 1),
                translation: kjv(),
                tier: FtsTier::Phrase,
            },
            RankedFts {
                verse: r(2, 1, 1),
                translation: kjv(),
                tier: FtsTier::And,
            },
            RankedFts {
                verse: r(3, 1, 1),
                translation: kjv(),
                tier: FtsTier::And,
            },
        ];
        let vec = vec![
            VectorHit {
                verse: r(3, 1, 1),
                cosine: 0.9,
            },
            VectorHit {
                verse: r(4, 1, 1),
                cosine: 0.8,
            },
            VectorHit {
                verse: r(5, 1, 1),
                cosine: 0.39,
            },
        ];
        let out = fuse(&fts, Some(&vec), 10);
        assert_eq!(out[0].verse, r(1, 1, 1), "phrase match ranks first");
        // 3:1:1 has FTS rank 3 and vector rank 1: 1/63 + 1/61 beats 2:1:1's 1/62.
        assert_eq!(out[1].verse, r(3, 1, 1));
        assert!((out[1].score - (1.0 / 63.0 + 1.0 / 61.0)).abs() < 1e-6);
        assert!(
            out.iter().all(|f| f.verse != r(5, 1, 1)),
            "below cosine floor dropped"
        );
        assert!(matches!(
            out.iter().find(|f| f.verse == r(4, 1, 1)).unwrap().kind,
            ScoreKind::Cosine { .. }
        ));
        let fts_only = fuse(&fts, None, 10);
        assert!(fts_only.iter().all(|f| f.kind == ScoreKind::Keyword));
    }
}
