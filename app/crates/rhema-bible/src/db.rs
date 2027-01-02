//! Read-only access to the bundled Bible DB (DATA-15, DATA-16, DATA-19).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rhema_core::{PassageRef, TranslationCode, canon};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::schema::{MANIFEST_KEY, MANIFEST_VERSION, Manifest, SCHEMA_VERSION};
use crate::store::{BookName, Builder, Catalog, Translation, TranslationInfo};
use crate::BibleError;

/// One read-only connection to the Bible DB plus the shared [`Catalog`].
///
/// A connection is not shared between threads: each worker opens its own with
/// [`BibleDb::connect_another`], so there is no global mutex (DATA-15).
#[derive(Debug)]
pub struct BibleDb {
    pub(crate) conn: Connection,
    path: PathBuf,
    catalog: Arc<Catalog>,
    manifest: Arc<Manifest>,
}

/// A cross-reference target, kept as a range (DATA-19). A single verse has
/// `chapter_start == chapter_end && verse_start == verse_end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrossRef {
    pub book: u8,
    pub chapter_start: u16,
    pub verse_start: u16,
    pub chapter_end: u16,
    pub verse_end: u16,
    pub votes: i64,
}

impl CrossRef {
    pub fn start(&self) -> PassageRef {
        PassageRef { book: self.book, chapter: self.chapter_start, verse: self.verse_start }
    }
    pub fn end(&self) -> PassageRef {
        PassageRef { book: self.book, chapter: self.chapter_end, verse: self.verse_end }
    }
    pub fn is_range(&self) -> bool {
        self.start() != self.end()
    }
}

/// `file:` URI for `path` with `immutable=1`, so SQLite never creates `-wal`/`-shm` and never
/// takes a lock (DATA-15). The path is made absolute and percent-encoded. Open it with
/// `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI`.
pub fn immutable_uri(path: &Path) -> Result<String, BibleError> {
    let abs = std::fs::canonicalize(path).map_err(|e| BibleError::Open(format!("{}: {e}", path.display())))?;
    let s = abs.to_str().ok_or_else(|| BibleError::Open(format!("{}: path is not UTF-8", abs.display())))?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s).replace('\\', "/");
    let mut out = String::from("file://");
    if !s.starts_with('/') {
        out.push('/'); // Windows drive path: file:///C:/…
    }
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out.push_str("?immutable=1");
    Ok(out)
}

fn connect(path: &Path) -> Result<Connection, BibleError> {
    let uri = immutable_uri(path)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&uri, flags).map_err(|e| BibleError::Open(format!("{}: {e}", path.display())))?;
    conn.set_prepared_statement_cache_capacity(32);
    Ok(conn)
}

impl BibleDb {
    /// Opens `path` immutable and read-only, then validates it (DATA-16): `rhema_metadata` and a
    /// supported manifest exist, `user_version` is supported, and every translation's verse
    /// count matches both the `translations` table and the manifest. Any failure is
    /// [`BibleError::Damaged`]; Bible features should then be disabled with
    /// [`crate::DAMAGED_MESSAGE`].
    pub fn open(path: impl AsRef<Path>) -> Result<Self, BibleError> {
        let path = path.as_ref();
        let conn = connect(path)?;
        // A query that fails while validating (a missing table or column, a page that does not
        // read) is a damaged file, not a transient query error.
        let (catalog, manifest) = validate(&conn).map_err(|e| match e {
            BibleError::Sql(e) => damaged(e.to_string()),
            other => other,
        })?;
        Ok(Self { conn, path: path.to_owned(), catalog: Arc::new(catalog), manifest: Arc::new(manifest) })
    }

    /// Another connection to the same, already validated file, for another worker thread.
    pub fn connect_another(&self) -> Result<Self, BibleError> {
        Ok(Self {
            conn: connect(&self.path)?,
            path: self.path.clone(),
            catalog: self.catalog.clone(),
            manifest: self.manifest.clone(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.catalog
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Reads a whole translation into memory for the [`crate::VerseStore`].
    pub fn load_translation(&self, code: &TranslationCode) -> Result<Arc<Translation>, BibleError> {
        let info = self.catalog.get(code).cloned().ok_or_else(|| BibleError::NotInstalled(code.clone()))?;
        let mut books: Vec<BookName> = vec![BookName { name: String::new(), abbreviation: String::new() }; canon::BOOKS.len()];
        let mut stmt = self
            .conn
            .prepare_cached("SELECT book_number, name, abbreviation FROM books WHERE translation_code = ?1")?;
        let rows = stmt.query_map([code.as_str()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows {
            let (b, mut name, abbreviation) = row?;
            // Some of the files call it that; everyone else calls it Revelation (#138).
            if name == "Revelation of John" {
                "Revelation".clone_into(&mut name);
            }
            let slot = usize::try_from(b).ok().and_then(|b| b.checked_sub(1)).and_then(|i| books.get_mut(i));
            match slot {
                Some(s) => *s = BookName { name, abbreviation },
                None => return Err(BibleError::Damaged(format!("{code}: book number {b} out of range"))),
            }
        }
        let mut t = Builder::new();
        let mut stmt = self.conn.prepare_cached(
            "SELECT book_number, chapter, verse, text FROM verses WHERE translation_code = ?1
             ORDER BY book_number, chapter, verse",
        )?;
        let mut rows = stmt.query([code.as_str()])?;
        let mut n: u32 = 0;
        while let Some(r) = rows.next()? {
            let (b, c, v): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let text = r.get_ref(3)?.as_str().map_err(rusqlite::Error::from)?;
            let ok = match (u8::try_from(b), u16::try_from(c), u16::try_from(v)) {
                (Ok(b), Ok(c), Ok(v)) => t.push(b, c, v, text),
                _ => false,
            };
            if !ok {
                return Err(BibleError::Damaged(format!("{code}: verse {b}.{c}.{v} outside the canon")));
            }
            n += 1;
        }
        if n != info.verse_count {
            return Err(BibleError::Damaged(format!("{code}: {n} verses, expected {}", info.verse_count)));
        }
        let t = t.finish(info, books).ok_or_else(|| BibleError::Damaged(format!("{code}: too much text")))?;
        Ok(Arc::new(t))
    }

    /// One verse straight from the file, as [`Translation::text`] gives it: for a translation that is
    /// not in memory. Takes some microseconds.
    pub fn text(&self, code: &TranslationCode, r: PassageRef) -> Result<Option<Arc<str>>, BibleError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT text FROM verses WHERE translation_code = ?1 AND book_number = ?2 AND chapter = ?3 AND verse = ?4",
        )?;
        let mut rows = stmt.query(params![code.as_str(), r.book, r.chapter, r.verse])?;
        let Some(row) = rows.next()? else { return Ok(None) };
        let text = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
        Ok((!text.trim().is_empty()).then(|| text.into()))
    }

    /// A translation's name for `book` straight from the file, as [`Translation::book_name`] gives it.
    pub fn book_name(&self, code: &TranslationCode, book: u8) -> Result<Option<String>, BibleError> {
        let mut stmt = self.conn.prepare_cached("SELECT name FROM books WHERE translation_code = ?1 AND book_number = ?2")?;
        let name: Option<String> = stmt.query_row(params![code.as_str(), book], |r| r.get(0)).optional()?;
        Ok(name.filter(|n| !n.is_empty()).or_else(|| canon::book(book).map(|b| b.english.to_owned())))
    }

    /// Cross-references from one verse: votes descending, then canonical order; rows with
    /// negative votes excluded; every target keeps its range (DATA-19).
    pub fn cross_references(&self, from: PassageRef) -> Result<Vec<CrossRef>, BibleError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT to_book, to_chapter_start, to_verse_start, to_chapter_end, to_verse_end, votes
             FROM cross_references
             WHERE from_book = ?1 AND from_chapter = ?2 AND from_verse = ?3 AND votes >= 0
             ORDER BY votes DESC, to_book, to_chapter_start, to_verse_start, to_chapter_end, to_verse_end",
        )?;
        let rows = stmt.query_map(params![from.book, from.chapter, from.verse], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, i64>(5)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (b, cs, vs, ce, ve, votes) = row?;
            let conv = || -> Option<CrossRef> {
                Some(CrossRef {
                    book: u8::try_from(b).ok()?,
                    chapter_start: u16::try_from(cs).ok()?,
                    verse_start: u16::try_from(vs).ok()?,
                    chapter_end: u16::try_from(ce).ok()?,
                    verse_end: u16::try_from(ve).ok()?,
                    votes,
                })
            };
            out.push(conv().ok_or_else(|| BibleError::Damaged(format!("cross reference {b}.{cs}.{vs} out of range")))?);
        }
        Ok(out)
    }
}

fn damaged(msg: impl Into<String>) -> BibleError {
    BibleError::Damaged(msg.into())
}

fn validate(conn: &Connection) -> Result<(Catalog, Manifest), BibleError> {
    let has_meta: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'rhema_metadata'", [], |_| Ok(true))
        .optional()
        .map_err(|e| damaged(format!("not a Bible database: {e}")))?
        .unwrap_or(false);
    if !has_meta {
        return Err(damaged("rhema_metadata is missing"));
    }
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != SCHEMA_VERSION {
        return Err(damaged(format!("schema version {version} is not supported (expected {SCHEMA_VERSION})")));
    }
    let raw: String = conn
        .query_row("SELECT value FROM rhema_metadata WHERE key = ?1", [MANIFEST_KEY], |r| r.get(0))
        .optional()?
        .ok_or_else(|| damaged("source_manifest is missing"))?;
    let manifest: Manifest = serde_json::from_str(&raw).map_err(|e| damaged(format!("source_manifest is unreadable: {e}")))?;
    if manifest.version != MANIFEST_VERSION {
        return Err(damaged(format!("manifest version {} is not supported", manifest.version)));
    }

    let mut stmt = conn.prepare(
        "SELECT code, title, native_title, language, license, public_domain, notice_file, sort_order, verse_count
         FROM translations ORDER BY sort_order, code",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, i64>(8)?,
        ))
    })?;
    let mut translations = Vec::new();
    for row in rows {
        let (code, title, native_title, language, license, pd, notice_file, sort_order, verse_count) = row?;
        let tc = TranslationCode::new(&code).map_err(|e| damaged(e.to_string()))?;
        let verse_count = u32::try_from(verse_count).map_err(|_| damaged(format!("{code}: bad verse_count")))?;
        translations.push(TranslationInfo {
            code: tc,
            title,
            native_title,
            language,
            license,
            public_domain: pd != 0,
            notice_file,
            sort_order,
            verse_count,
        });
    }

    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut stmt = conn.prepare("SELECT translation_code, COUNT(*) FROM verses GROUP BY translation_code")?;
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (code, n) = row?;
        counts.insert(code, u32::try_from(n).unwrap_or(u32::MAX));
    }
    if translations.len() != manifest.translations.len() {
        return Err(damaged(format!(
            "{} translations installed, manifest lists {}",
            translations.len(),
            manifest.translations.len()
        )));
    }
    for t in &translations {
        let code = t.code.as_str();
        let actual = counts.get(code).copied().unwrap_or(0);
        let listed = manifest
            .translations
            .iter()
            .find(|m| m.code == code)
            .ok_or_else(|| damaged(format!("{code} is not in the manifest")))?;
        if actual != t.verse_count || actual != listed.verses {
            return Err(damaged(format!(
                "{code}: {actual} verses, translations table says {}, manifest says {}",
                t.verse_count, listed.verses
            )));
        }
    }
    if counts.len() != translations.len() {
        return Err(damaged("verses reference a translation that is not installed"));
    }

    let mut chapter_max = HashMap::new();
    let mut stmt = conn.prepare("SELECT book_number, chapter, max_verse FROM chapter_max_verse")?;
    for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))? {
        let (b, c, m) = row?;
        match (u8::try_from(b), u16::try_from(c), u16::try_from(m)) {
            (Ok(b), Ok(c), Ok(m)) => chapter_max.insert((b, c), m),
            _ => return Err(damaged(format!("chapter_max_verse row {b}.{c} out of range"))),
        };
    }
    Ok((Catalog { translations, chapter_max }, manifest))
}
