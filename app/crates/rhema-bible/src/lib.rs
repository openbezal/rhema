//! Read-only Bible database, in-memory VerseStore, versification and search (06-data §1.2–1.4).
//!
//! - [`BibleDb`] opens the bundled DB immutable and validates it (DATA-15, DATA-16).
//! - [`BibleDb::load_translation`] reads a translation into a [`Translation`]; a [`VerseStore`]
//!   holds the resident ones and implements [`rhema_core::VerseLookup`] for Core.
//! - [`BibleDb::search_typed`] and [`BibleDb::search_transcript`] never pass raw input to FTS5.
//! - [`pack`] is one translation as churches download it; [`write`] makes a DB of several.
//! - [`schema`] is the DB format.
//!
//! Verse identity is always translation code + canonical book/chapter/verse; row ids never leave
//! this crate.

#![forbid(unsafe_code)]

mod db;
pub mod pack;
pub mod query;
pub mod schema;
mod search;
mod store;
pub mod write;

pub use db::{BibleDb, CrossRef, immutable_uri};
pub use search::{ScoreKind, SearchHit, Tier};
pub use store::{BookName, Catalog, ChapterVerse, DEFAULT_LRU, Translation, TranslationInfo, VerseStore};

use rhema_core::TranslationCode;

/// What the operator sees when the Bible DB fails validation (DATA-16).
pub const DAMAGED_MESSAGE: &str = "Bible data is damaged or from an unsupported version. Reinstall Rhema.";

#[derive(Debug, thiserror::Error)]
pub enum BibleError {
    #[error("cannot open the Bible database: {0}")]
    Open(String),
    /// The file is not a supported, intact Bible DB. Show [`DAMAGED_MESSAGE`].
    #[error("Bible database is damaged or unsupported: {0}")]
    Damaged(String),
    #[error("translation {0} is not installed")]
    NotInstalled(TranslationCode),
    #[error("Bible database query failed: {0}")]
    Sql(#[from] rusqlite::Error),
}

impl BibleError {
    /// Whether Bible features must be disabled with [`DAMAGED_MESSAGE`].
    pub fn is_damaged(&self) -> bool {
        matches!(self, BibleError::Open(_) | BibleError::Damaged(_))
    }
}

#[cfg(test)]
mod tests;
