//! Where translations come from. Every source kind yields the same [`SourceTranslation`]s, which
//! are then validated against the spec and written by source-independent code.

use std::collections::BTreeMap;

use crate::BuildError;

/// Source kinds of 06-data §4.2 plus the v1 legacy DB. Only [`SourceKind::LegacyDb`] has an
/// implementation today ([`crate::legacy::LegacyDb`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// The v0.3.x `data/rhema.db` (tables keyed by numeric translation id).
    LegacyDb,
    /// A pinned eBible VPL archive (DATA-10). Not implemented yet.
    EbibleVpl,
    /// A pinned scrollmapper JSON file. Not implemented yet.
    ScrollmapperJson,
}

/// A translation as a source delivers it, before validation. Coordinates stay wide (`i64`) so
/// validation, not a conversion, rejects out-of-range values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTranslation {
    /// Raw code; validated against the spec and `TranslationCode`.
    pub code: String,
    pub title: String,
    pub native_title: Option<String>,
    pub language: String,
    pub license: String,
    pub public_domain: bool,
    pub books: Vec<SourceBook>,
    pub verses: Vec<SourceVerse>,
    /// Input file name → sha256, for the manifest (DATA-07).
    pub inputs: BTreeMap<String, String>,
}

/// A book with its canonical number already resolved by the source, using only the rules of
/// DATA-03 (explicit number, then book code, then alias) and never array position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceBook {
    pub number: i64,
    pub name: String,
    pub abbreviation: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceVerse {
    pub book: i64,
    pub chapter: i64,
    pub verse: i64,
    pub text: String,
}

/// A source of translations. A future `ebible_vpl` or `scrollmapper_json` reader implements
/// this and plugs into [`crate::build`] unchanged.
pub trait Source {
    fn kind(&self) -> SourceKind;
    /// Reads every translation the source holds. Must fail rather than skip anything it
    /// cannot read (DATA-01).
    fn load(&self) -> Result<Vec<SourceTranslation>, BuildError>;
}
