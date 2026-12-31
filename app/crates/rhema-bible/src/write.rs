//! Writing the DB: temp file in the output dir, one transaction, checks, close, fsync, rename
//! (DATA-05, DATA-54). `bible-build` does it from the publishers' files, the app from [`crate::pack`]s.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rhema_core::TranslationCode;
use rhema_core::canon::{self, Testament};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

use crate::schema::{MANIFEST_KEY, MANIFEST_VERSION, Manifest, ManifestTranslation, OSIS, SCHEMA_SQL, SCHEMA_VERSION};

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("check failed: {0}")]
    Check(String),
}

/// A whole translation, already checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationText {
    pub code: TranslationCode,
    pub title: String,
    pub native_title: Option<String>,
    pub language: String,
    pub license: String,
    pub public_domain: bool,
    /// `(name, abbreviation)` indexed by book number − 1.
    pub books: Vec<(String, String)>,
    /// `(book, chapter, verse, text)` in canonical order.
    pub verses: Vec<(u8, u16, u16, String)>,
    /// Input file name → sha256.
    pub inputs: BTreeMap<String, String>,
}

/// One cross reference, both ends in canonical numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XrefRow {
    pub from: (u8, u16, u16),
    pub to_book: u8,
    pub to_start: (u16, u16),
    pub to_end: (u16, u16),
    pub votes: i64,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

impl TranslationText {
    /// sha256 over `book\tchapter\tverse\ttext\n` in canonical order.
    pub fn sha256(&self) -> String {
        let mut h = Sha256::new();
        for (b, c, v, text) in &self.verses {
            h.update(format!("{b}\t{c}\t{v}\t{text}\n").as_bytes());
        }
        hex(&h.finalize())
    }
}

/// What a database of `translations` says about itself.
pub fn manifest(tool: &str, spec_sha256: String, translations: &[TranslationText], cross_references_sha256: Option<String>) -> Manifest {
    let translations = translations.iter().map(|t| ManifestTranslation {
        code: t.code.as_str().to_owned(),
        inputs: t.inputs.clone(),
        verses: u32::try_from(t.verses.len()).unwrap_or(u32::MAX),
        text_sha256: t.sha256(),
    });
    Manifest {
        version: MANIFEST_VERSION,
        tool: tool.to_owned(),
        schema_sha256: sha256_hex(SCHEMA_SQL.as_bytes()),
        spec_sha256,
        translations: translations.collect(),
        cross_references_sha256,
    }
}

const TEMP_PREFIX: &str = ".rhema-build-";

/// Deletes the temp DB (and any journal) unless disarmed.
struct TempGuard(Option<PathBuf>);

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            remove_with_sidecars(&p);
        }
    }
}

fn remove_with_sidecars(p: &Path) {
    let _ = std::fs::remove_file(p);
    for s in ["-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{s}", p.display()));
    }
}

/// Removes temp files a killed build left behind (acceptance A5).
fn remove_stale_temps(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn temp_path(dir: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    dir.join(format!("{TEMP_PREFIX}{}-{nanos:x}.db", std::process::id()))
}

fn populate(conn: &mut Connection, translations: &[TranslationText], xrefs: &[XrefRow], manifest: &Manifest) -> Result<(), WriteError> {
    conn.execute_batch(
        "PRAGMA page_size = 4096; PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA foreign_keys = ON;",
    )?;
    conn.execute_batch(SCHEMA_SQL)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;

    let tx = conn.transaction()?;
    {
        let mut ins_t = tx.prepare(
            "INSERT INTO translations (code, title, native_title, language, license, public_domain, notice_file, sort_order, verse_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        let mut ins_b = tx.prepare("INSERT INTO books (translation_code, book_number, name, abbreviation) VALUES (?1, ?2, ?3, ?4)")?;
        let mut ins_v = tx.prepare(
            "INSERT INTO verses (id, translation_code, book_number, chapter, verse, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut id: i64 = 0;
        for (order, t) in translations.iter().enumerate() {
            let code = t.code.as_str();
            ins_t.execute(params![
                code,
                t.title,
                t.native_title,
                t.language,
                t.license,
                t.public_domain,
                format!("licenses/{code}-NOTICE.txt"),
                i64::try_from(order).unwrap_or(i64::MAX),
                i64::try_from(t.verses.len()).unwrap_or(i64::MAX),
            ])?;
            for (i, (name, abbr)) in t.books.iter().enumerate() {
                ins_b.execute(params![code, i64::try_from(i + 1).unwrap_or(0), name, abbr])?;
            }
            // Ids follow sort order and canonical order, so they are deterministic (DATA-06). They
            // exist only for the FTS join.
            for (b, c, v, text) in &t.verses {
                id += 1;
                ins_v.execute(params![id, code, b, c, v, text])?;
            }
        }

        let mut ins_c = tx.prepare("INSERT INTO canon (book_number, usfm, osis, name, chapters, testament) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
        for (b, osis) in canon::BOOKS.iter().zip(OSIS) {
            let t = match b.testament {
                Testament::Old => "OT",
                Testament::New => "NT",
            };
            ins_c.execute(params![b.number, b.usfm, osis, b.english, b.chapters, t])?;
        }

        let mut ins_x = tx.prepare(
            "INSERT INTO cross_references (from_book, from_chapter, from_verse, to_book, to_chapter_start, to_verse_start,
             to_chapter_end, to_verse_end, votes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        for x in xrefs {
            ins_x.execute(params![x.from.0, x.from.1, x.from.2, x.to_book, x.to_start.0, x.to_start.1, x.to_end.0, x.to_end.1, x.votes])?;
        }
    }
    tx.execute_batch(
        "INSERT INTO chapter_max_verse (book_number, chapter, max_verse)
             SELECT book_number, chapter, MAX(verse) FROM verses GROUP BY book_number, chapter ORDER BY 1, 2;
         INSERT INTO verses_fts(verses_fts) VALUES ('rebuild');
         INSERT INTO verses_fts(verses_fts) VALUES ('optimize');",
    )?;
    let json = serde_json::to_string(manifest).map_err(|e| WriteError::Check(e.to_string()))?;
    tx.execute("INSERT INTO rhema_metadata (key, value) VALUES (?1, ?2)", params![MANIFEST_KEY, json])?;
    tx.commit()?;

    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(WriteError::Check(format!("integrity_check: {integrity}")));
    }
    let fk_violations: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    if fk_violations != 0 {
        return Err(WriteError::Check(format!("foreign_key_check: {fk_violations} violations")));
    }
    // FTS5 index against its content table (rank = 1 compares with the external content).
    conn.execute("INSERT INTO verses_fts(verses_fts, rank) VALUES ('integrity-check', 1)", [])
        .map_err(|e| WriteError::Check(format!("FTS integrity-check: {e}")))?;
    conn.execute_batch("ANALYZE; PRAGMA optimize;")?;
    Ok(())
}

/// Replaces `to` with `from`, retrying sharing violations (Windows antivirus, indexer) 5 times
/// over about a second (DATA-54).
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..6 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::PermissionDenied) || e.raw_os_error() == Some(32) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// Flushes `path` to disk. The handle is opened for writing: Windows refuses `FlushFileBuffers`
/// on a read-only handle with "Access is denied".
pub fn fsync_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.sync_all()
}

/// Builds the DB at `out` atomically. On any failure `out` is untouched and the temp file is gone.
pub fn write_db(out: &Path, translations: &[TranslationText], xrefs: &[XrefRow], manifest: &Manifest) -> Result<(), WriteError> {
    let dir = match out.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_owned(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&dir)?;
    remove_stale_temps(&dir);
    let tmp = temp_path(&dir);
    let mut guard = TempGuard(Some(tmp.clone()));

    let mut conn = Connection::open(&tmp)?;
    populate(&mut conn, translations, xrefs, manifest)?;
    // Every statement above is finalised (dropped); close explicitly so errors surface and
    // Windows can rename the file (DATA-54).
    conn.close().map_err(|(_, e)| e)?;
    fsync_file(&tmp)?;
    rename_with_retry(&tmp, out)?;
    guard.0 = None;
    #[cfg(unix)]
    std::fs::File::open(&dir)?.sync_all()?;
    Ok(())
}
