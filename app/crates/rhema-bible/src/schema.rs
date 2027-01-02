//! The bundled Bible database format (06-data §4.3). `bible-build` writes it, [`crate::BibleDb`]
//! reads it; both use the constants here so the two can never drift apart.

use serde::{Deserialize, Serialize};

/// `PRAGMA user_version` of a supported Bible DB.
pub const SCHEMA_VERSION: i64 = 1;

/// `version` of the `source_manifest` JSON in `rhema_metadata`.
pub const MANIFEST_VERSION: u32 = 4;

/// Key of the build manifest in `rhema_metadata`.
pub const MANIFEST_KEY: &str = "source_manifest";

/// The schema, exactly as 06-data §4.3. Its sha256 is recorded in the manifest.
pub const SCHEMA_SQL: &str = "\
CREATE TABLE translations (code TEXT PRIMARY KEY, title TEXT NOT NULL, native_title TEXT,
  language TEXT NOT NULL, license TEXT NOT NULL, public_domain INTEGER NOT NULL,
  notice_file TEXT NOT NULL, sort_order INTEGER NOT NULL, verse_count INTEGER NOT NULL);
CREATE TABLE books (translation_code TEXT NOT NULL REFERENCES translations(code),
  book_number INTEGER NOT NULL CHECK (book_number BETWEEN 1 AND 66), name TEXT NOT NULL,
  abbreviation TEXT NOT NULL, PRIMARY KEY (translation_code, book_number)) WITHOUT ROWID;
CREATE TABLE verses (id INTEGER PRIMARY KEY,
  translation_code TEXT NOT NULL, book_number INTEGER NOT NULL, chapter INTEGER NOT NULL,
  verse INTEGER NOT NULL, text TEXT NOT NULL,
  UNIQUE (translation_code, book_number, chapter, verse),
  FOREIGN KEY (translation_code, book_number) REFERENCES books(translation_code, book_number));
CREATE VIRTUAL TABLE verses_fts USING fts5(text, content='verses', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2');
CREATE TABLE canon (book_number INTEGER PRIMARY KEY, usfm TEXT, osis TEXT, name TEXT,
  chapters INTEGER, testament TEXT CHECK (testament IN ('OT','NT')));
CREATE TABLE chapter_max_verse (book_number INTEGER, chapter INTEGER, max_verse INTEGER,
  PRIMARY KEY (book_number, chapter)) WITHOUT ROWID;
CREATE TABLE cross_references (from_book INTEGER, from_chapter INTEGER, from_verse INTEGER,
  to_book INTEGER, to_chapter_start INTEGER, to_verse_start INTEGER,
  to_chapter_end INTEGER, to_verse_end INTEGER, votes INTEGER NOT NULL);
CREATE INDEX xref_from ON cross_references(from_book, from_chapter, from_verse, votes DESC);
CREATE TABLE rhema_metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

/// `rhema_metadata.source_manifest` (06-data §4.3, DATA-07). Holds no wall-clock time (DATA-06).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    /// `bible-build <semver>`.
    pub tool: String,
    pub schema_sha256: String,
    pub spec_sha256: String,
    pub translations: Vec<ManifestTranslation>,
    /// `None` when the build had no cross-reference input.
    pub cross_references_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestTranslation {
    pub code: String,
    /// Input file name → sha256, sorted by name.
    pub inputs: std::collections::BTreeMap<String, String>,
    pub verses: u32,
    /// sha256 over `book\tchapter\tverse\ttext\n` in canonical order (embeddings provenance, DATA-26).
    pub text_sha256: String,
}

/// OSIS book abbreviations, indexed by canonical number − 1 (the openbible.info cross-reference
/// format and the `canon.osis` column).
pub const OSIS: [&str; 66] = [
    "Gen", "Exod", "Lev", "Num", "Deut", "Josh", "Judg", "Ruth", "1Sam", "2Sam", "1Kgs", "2Kgs",
    "1Chr", "2Chr", "Ezra", "Neh", "Esth", "Job", "Ps", "Prov", "Eccl", "Song", "Isa", "Jer", "Lam",
    "Ezek", "Dan", "Hos", "Joel", "Amos", "Obad", "Jonah", "Mic", "Nah", "Hab", "Zeph", "Hag",
    "Zech", "Mal", "Matt", "Mark", "Luke", "John", "Acts", "Rom", "1Cor", "2Cor", "Gal", "Eph",
    "Phil", "Col", "1Thess", "2Thess", "1Tim", "2Tim", "Titus", "Phlm", "Heb", "Jas", "1Pet",
    "2Pet", "1John", "2John", "3John", "Jude", "Rev",
];

/// Canonical book number for an OSIS abbreviation (exact, case-sensitive as OSIS is).
pub fn book_by_osis(code: &str) -> Option<u8> {
    OSIS.iter().position(|o| *o == code).and_then(|i| u8::try_from(i + 1).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osis_round_trip() {
        assert_eq!(book_by_osis("Gen"), Some(1));
        assert_eq!(book_by_osis("John"), Some(43));
        assert_eq!(book_by_osis("Rev"), Some(66));
        assert_eq!(book_by_osis("john"), None);
        assert_eq!(OSIS.len(), rhema_core::canon::BOOKS.len());
    }
}
