//! The v0.3.x `data/rhema.db` as a source.
//!
//! Its translation ids are row ids and are never trusted across files: id 1 is AMP, not KJV.
//! Inside the legacy file, `translation_id` is only used to join rows to their own
//! `translations.abbreviation`, and every row leaves this module keyed by that code. The
//! denormalised `verses.book_id`, `book_name` and `book_abbreviation` columns are ignored.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::source::{Source, SourceBook, SourceKind, SourceTranslation, SourceVerse};
use crate::{BuildError, sha256_file};

pub struct LegacyDb {
    path: PathBuf,
}

impl LegacyDb {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn open(&self) -> Result<Connection, BuildError> {
        let wal = PathBuf::from(format!("{}-wal", self.path.display()));
        if std::fs::metadata(&wal).is_ok_and(|m| m.len() > 0) {
            // Immutable mode would silently ignore committed pages still in the WAL.
            return Err(BuildError::Input(format!(
                "{} has a non-empty -wal file; checkpoint it first (sqlite3 <db> 'PRAGMA wal_checkpoint(TRUNCATE)')",
                self.path.display()
            )));
        }
        let uri = rhema_bible::immutable_uri(&self.path).map_err(|e| BuildError::Input(e.to_string()))?;
        Ok(Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?)
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl Source for LegacyDb {
    fn kind(&self) -> SourceKind {
        SourceKind::LegacyDb
    }

    fn load(&self) -> Result<Vec<SourceTranslation>, BuildError> {
        let conn = self.open()?;
        let input_hash = sha256_file(&self.path)?;
        let inputs = BTreeMap::from([(file_name(&self.path), input_hash)]);

        let mut by_id: HashMap<i64, SourceTranslation> = HashMap::new();
        let mut stmt = conn.prepare("SELECT id, abbreviation, title, language, license, is_copyrighted FROM translations")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?))
        })?;
        for row in rows {
            let (id, code, title, language, license, copyrighted) = row?;
            by_id.insert(
                id,
                SourceTranslation {
                    code,
                    title,
                    native_title: None,
                    language,
                    license,
                    public_domain: copyrighted == 0,
                    books: Vec::new(),
                    verses: Vec::new(),
                    inputs: inputs.clone(),
                },
            );
        }

        let orphan = |what: &str, id: i64| BuildError::Input(format!("legacy {what} row references unknown translation id {id}"));
        let mut stmt = conn.prepare("SELECT translation_id, book_number, name, abbreviation FROM books")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
        for row in rows {
            let (tid, number, name, abbreviation) = row?;
            by_id.get_mut(&tid).ok_or_else(|| orphan("books", tid))?.books.push(SourceBook { number, name, abbreviation });
        }

        let mut stmt = conn.prepare("SELECT translation_id, book_number, chapter, verse, text FROM verses")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let tid: i64 = r.get(0)?;
            let v = SourceVerse { book: r.get(1)?, chapter: r.get(2)?, verse: r.get(3)?, text: r.get(4)? };
            by_id.get_mut(&tid).ok_or_else(|| orphan("verses", tid))?.verses.push(v);
        }

        let mut out: Vec<SourceTranslation> = by_id.into_values().collect();
        out.sort_by(|a, b| a.code.cmp(&b.code));
        Ok(out)
    }
}
