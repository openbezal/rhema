//! Full-text search over the bundled DB (DATA-20 – DATA-25).

use std::collections::HashSet;
use std::sync::Arc;

use rhema_core::{PassageRef, TranslationCode, VerseRef};
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use crate::query::{quote, transcript_queries, typed_match};
use crate::{BibleDb, BibleError};

/// What a result's `score` means (DATA-25). An FTS rank is a raw bm25 value (lower is better,
/// usually negative) and must never be shown as a percentage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreKind {
    FtsRank,
    Cosine,
    Hybrid,
    Reference,
}

/// Which transcript-search tier found a result (DATA-21).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Typed search (one tier, every word required).
    Typed,
    Phrase,
    All,
    Any,
}

/// One search result with its full verse identity.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub verse: VerseRef,
    pub text: Arc<str>,
    pub score_kind: ScoreKind,
    /// Raw score as `score_kind` defines it; for `fts_rank`, bm25 of the best-ranked
    /// translation's row. Scores from different tiers are not comparable.
    pub score: f64,
    pub tier: Tier,
    /// Found by the exact-phrase tier.
    pub phrase_match: bool,
}

impl BibleDb {
    /// Operator search box (DATA-20): input is NFC-normalised, split into words and each word is
    /// quoted, so FTS syntax is literal. Ranked by bm25 within the primary translation only.
    pub fn search_typed(&self, input: &str, primary: &TranslationCode, limit: usize) -> Result<Vec<SearchHit>, BibleError> {
        if !self.catalog().has(primary) {
            return Err(BibleError::NotInstalled(primary.clone()));
        }
        let Some(expr) = typed_match(input) else { return Ok(Vec::new()) };
        self.fts(&expr, std::slice::from_ref(primary), limit, Tier::Typed)
    }

    /// Transcript search for detection and Suggestions (DATA-21, DATA-22): phrase, then AND, then
    /// OR, each later tier only while unique verses are below `limit`. Results are unique per
    /// canonical verse across `translations`; earlier tiers come first.
    pub fn search_transcript(
        &self,
        input: &str,
        translations: &[TranslationCode],
        limit: usize,
    ) -> Result<Vec<SearchHit>, BibleError> {
        for code in translations {
            if !self.catalog().has(code) {
                return Err(BibleError::NotInstalled(code.clone()));
            }
        }
        if translations.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let q = transcript_queries(input);
        let mut out: Vec<SearchHit> = Vec::new();
        let mut seen: HashSet<PassageRef> = HashSet::new();
        for (tier, expr) in [(Tier::Phrase, q.phrase), (Tier::All, q.all), (Tier::Any, q.any)] {
            if out.len() >= limit {
                break;
            }
            let Some(expr) = expr else { continue };
            for hit in self.fts(&expr, translations, limit, tier)? {
                if out.len() >= limit {
                    break;
                }
                if seen.insert(hit.verse.passage) {
                    out.push(hit);
                }
            }
        }
        Ok(out)
    }

    /// One transcript-search tier over words the caller already chose (detection builds its own
    /// queries, DET-61). Every word is quoted. Unique per canonical verse, best first.
    pub fn search_terms(
        &self,
        tier: Tier,
        terms: &[String],
        translations: &[TranslationCode],
        limit: usize,
    ) -> Result<Vec<SearchHit>, BibleError> {
        let terms: Vec<&String> = terms.iter().filter(|t| t.chars().any(char::is_alphanumeric)).collect();
        if terms.is_empty() || translations.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let quoted = |sep: &str| terms.iter().map(|t| quote(t)).collect::<Vec<_>>().join(sep);
        let expr = match tier {
            Tier::Phrase => quote(&terms.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(" ")),
            Tier::Any => quoted(" OR "),
            Tier::All | Tier::Typed => quoted(" "),
        };
        self.fts(&expr, translations, limit, tier)
    }

    /// One FTS query: `limit × fanout` rows in a materialised CTE, then one row per canonical
    /// verse with its best rank, then the limit (DATA-22). `expr` must already be safe.
    fn fts(&self, expr: &str, translations: &[TranslationCode], limit: usize, tier: Tier) -> Result<Vec<SearchHit>, BibleError> {
        let placeholders = (0..translations.len()).map(|i| format!("?{}", i + 4)).collect::<Vec<_>>().join(", ");
        let sql = format!(
            "WITH hits AS MATERIALIZED (
                 SELECT v.translation_code AS code, v.book_number AS b, v.chapter AS c, v.verse AS vs,
                        v.text AS text, bm25(verses_fts) AS rank
                 FROM verses_fts JOIN verses v ON v.id = verses_fts.rowid
                 WHERE verses_fts MATCH ?1 AND v.translation_code IN ({placeholders})
                 ORDER BY rank, v.id
                 LIMIT ?2)
             SELECT code, b, c, vs, text, MIN(rank) AS best FROM hits
             GROUP BY b, c, vs ORDER BY best, b, c, vs LIMIT ?3"
        );
        let fanout = translations.len();
        let to_i64 = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let mut args: Vec<Value> = vec![
            Value::Text(expr.to_owned()),
            Value::Integer(to_i64(limit.saturating_mul(fanout))),
            Value::Integer(to_i64(limit)),
        ];
        args.extend(translations.iter().map(|c| Value::Text(c.as_str().to_owned())));
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, f64>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (code, b, c, v, text, score) = row?;
            let bad = || BibleError::Damaged(format!("search row {code} {b}.{c}.{v} is invalid"));
            let translation = TranslationCode::new(&code).map_err(|_| bad())?;
            let passage = PassageRef {
                book: u8::try_from(b).map_err(|_| bad())?,
                chapter: u16::try_from(c).map_err(|_| bad())?,
                verse: u16::try_from(v).map_err(|_| bad())?,
            };
            out.push(SearchHit {
                verse: VerseRef { translation, passage },
                text: text.into(),
                score_kind: ScoreKind::FtsRank,
                score,
                tier,
                phrase_match: tier == Tier::Phrase,
            });
        }
        Ok(out)
    }
}
