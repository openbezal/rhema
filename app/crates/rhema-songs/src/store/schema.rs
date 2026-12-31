//! `songs.sqlite3` schema and the checks a file must pass before it is used (SONG-111, SONG-115).

use std::path::Path;

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

pub(super) const USER_VERSION: i64 = 1;

/// Entry `n` moves a library from schema `n` to `n + 1`. Never edit a released entry.
const MIGRATIONS: &[&str] = &["
CREATE TABLE songs (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  book_key TEXT,
  number_key TEXT,
  revision INTEGER NOT NULL CHECK (revision > 0),
  saved_at INTEGER NOT NULL,
  doc TEXT NOT NULL);
CREATE UNIQUE INDEX songs_hymn ON songs (book_key, number_key)
  WHERE book_key IS NOT NULL AND number_key IS NOT NULL;
CREATE TABLE song_revisions (
  song_id TEXT NOT NULL REFERENCES songs (id) ON DELETE CASCADE,
  revision INTEGER NOT NULL,
  saved_at INTEGER NOT NULL,
  doc TEXT NOT NULL,
  PRIMARY KEY (song_id, revision)) WITHOUT ROWID;
CREATE TABLE libraries (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  name_key TEXT NOT NULL UNIQUE,
  code TEXT,
  code_key TEXT UNIQUE);
CREATE TABLE library_songs (
  library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
  song_id TEXT NOT NULL REFERENCES songs (id) ON DELETE CASCADE,
  PRIMARY KEY (library_id, song_id)) WITHOUT ROWID;
CREATE INDEX library_songs_song ON library_songs (song_id);
CREATE TABLE playlists (
  id TEXT PRIMARY KEY,
  library_id TEXT REFERENCES libraries (id) ON DELETE SET NULL,
  name TEXT NOT NULL,
  created INTEGER NOT NULL);
CREATE TABLE playlist_entries (
  id TEXT PRIMARY KEY,
  playlist_id TEXT NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  song_id TEXT REFERENCES songs (id) ON DELETE CASCADE,
  arrangement_id TEXT,
  arrangement_changed INTEGER NOT NULL DEFAULT 0,
  words TEXT,
  caption TEXT,
  theme TEXT,
  CHECK ((song_id IS NOT NULL AND arrangement_id IS NOT NULL) OR words IS NOT NULL));
CREATE INDEX playlist_entries_list ON playlist_entries (playlist_id, position);
CREATE INDEX playlist_entries_song ON playlist_entries (song_id);
CREATE TABLE templates (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  words TEXT NOT NULL,
  caption TEXT);
CREATE TABLE timers (
  id TEXT PRIMARY KEY,
  position INTEGER NOT NULL,
  doc TEXT NOT NULL);
"];

pub(super) fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = Transaction::new(conn, TransactionBehavior::Immediate)?;
    let from: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for step in MIGRATIONS
        .iter()
        .skip(usize::try_from(from).unwrap_or(usize::MAX))
    {
        tx.execute_batch(step)?;
    }
    tx.pragma_update(None, "user_version", USER_VERSION)?;
    tx.commit()
}

pub(super) fn configure(conn: &Connection) -> rusqlite::Result<()> {
    let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "journal mode is {mode}, expected wal"
        )));
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    // Views and triggers in a file from elsewhere must not run anything unusual.
    conn.pragma_update(None, "trusted_schema", false)?;
    conn.busy_timeout(std::time::Duration::from_millis(2000))?;
    Ok(())
}

/// Every check runs on a read-only connection, so a bad file is never modified.
/// `thorough` runs the slower `integrity_check` that backups need.
pub(super) fn check_readonly(path: &Path, thorough: bool) -> Result<(), String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("not a song library: {e}"))?;
    let uv: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| format!("not a song library: {e}"))?;
    if uv <= 0 {
        return Err("the song library has no schema version".into());
    }
    if uv > USER_VERSION {
        return Err(format!(
            "the song library was made by a newer Rhema (schema {uv})"
        ));
    }
    let pragma = if thorough {
        "PRAGMA integrity_check"
    } else {
        "PRAGMA quick_check"
    };
    let check: String = conn
        .query_row(pragma, [], |r| r.get(0))
        .map_err(|e| format!("the song library is corrupt: {e}"))?;
    if check != "ok" {
        return Err(format!("the song library is corrupt: {check}"));
    }
    if thorough {
        let mut st = conn
            .prepare("PRAGMA foreign_key_check")
            .map_err(|e| e.to_string())?;
        if st.exists([]).map_err(|e| e.to_string())? {
            return Err("the song library has broken links".into());
        }
    }
    for table in [
        "songs",
        "song_revisions",
        "libraries",
        "library_songs",
        "playlists",
        "playlist_entries",
        "templates",
        "timers",
    ] {
        conn.prepare(&format!("SELECT * FROM {table} LIMIT 1"))
            .map_err(|e| format!("the song library is missing its tables: {e}"))?;
    }
    Ok(())
}
