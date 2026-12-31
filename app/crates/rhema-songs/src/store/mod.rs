//! The song library file (SONG-111 – SONG-115).
//!
//! - One owner holds the only connection; the app keeps it on its store thread.
//! - Every change is one `BEGIN IMMEDIATE` transaction. The search index changes only after commit.
//! - A file that cannot be used is reported and never written, so nothing is made worse.

mod backup;
mod import;
mod libraries;
mod playlists;
mod schema;
mod songs;
#[cfg(test)]
mod tests;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

pub(crate) use backup::rename;
pub use backup::{Backup, BackupOutcome, KEEP_BACKUPS, list_backups, restore_backup, set_aside};
pub use import::{Added, Choice, Choices, ImportReport, Question, Standing};
pub use playlists::RemovedEntry;
pub use songs::{DeletedSong, KEEP_REVISIONS, Revision, SavedSong, StoredSong};

use crate::model::{SongError, SongId};
use crate::search::{Page, Query, SearchIndex};

pub const SONGS_FILE: &str = "songs.sqlite3";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// "Rhema can't open the song library" (SONG-115).
    #[error("Rhema can't open the song library: {reason}")]
    Unreadable { path: PathBuf, reason: String },
    #[error(
        "This song was changed elsewhere. Reload it. (expected revision {expected}, found {actual})"
    )]
    Stale { expected: u64, actual: u64 },
    #[error("There is no such {0}.")]
    NotFound(&'static str),
    #[error("This song is on air. Take it off the screen before deleting it.")]
    OnAir,
    #[error("Hymn number {0} is already used in that book.")]
    NumberTaken(String),
    #[error("Another one already has that name.")]
    NameTaken,
    #[error("Another hymn book already uses the code {0}.")]
    CodeTaken(String),
    #[error("Give it a name of 1 to 80 characters.")]
    BadName,
    #[error("A book code is 1 to 12 letters and digits, starting with a letter.")]
    BadCode,
    #[error("There are no words.")]
    NoWords,
    #[error(transparent)]
    Song(#[from] SongError),
    #[error("song library error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("song library file error: {0}")]
    Io(#[from] io::Error),
    #[error("song data error: {0}")]
    Json(#[from] serde_json::Error),
}

/// A song whose stored data no longer reads. The others stay usable, and it is never overwritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DamagedSong {
    pub id: String,
    pub title: String,
    pub reason: String,
}

#[derive(Debug)]
pub struct Opened {
    pub store: SongStore,
    /// No file existed and a new, empty library was made.
    pub created: bool,
    pub damaged: Vec<DamagedSong>,
}

#[derive(Debug)]
pub struct SongStore {
    conn: Connection,
    path: PathBuf,
    index: Arc<SearchIndex>,
}

fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn now_ms() -> i64 {
    unix_ms(SystemTime::now())
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn to_u64(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

fn is_unique(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _)
        if f.code == rusqlite::ErrorCode::ConstraintViolation
            && f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

fn tidy_name(name: &str) -> Result<String, StoreError> {
    let name = crate::parse::normalise(name);
    if (1..=80).contains(&name.chars().count()) {
        Ok(name)
    } else {
        Err(StoreError::BadName)
    }
}

/// Reads an id column. A value that is not an id means the row is damaged.
fn id_at<T: std::str::FromStr<Err: std::error::Error + Send + Sync + 'static>>(
    row: &rusqlite::Row<'_>,
    at: usize,
) -> rusqlite::Result<T> {
    row.get::<_, String>(at)?.parse().map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(e))
    })
}

impl SongStore {
    /// Opens the library at `path`, or makes a new one when there is no file.
    pub fn open(path: &Path) -> Result<Opened, StoreError> {
        let unreadable = |reason: String| StoreError::Unreadable {
            path: path.to_path_buf(),
            reason,
        };
        backup::finish_restore(path).map_err(|e| unreadable(e.to_string()))?;
        let created = match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                create(path).map_err(|e| unreadable(format!("could not create it: {e}")))?;
                true
            }
            Err(e) => return Err(unreadable(e.to_string())),
            Ok(m) if !m.is_file() => return Err(unreadable("it is not a regular file".into())),
            Ok(m) if m.len() == 0 => return Err(unreadable("the file is empty".into())),
            Ok(_) => {
                schema::check_readonly(path, false).map_err(unreadable)?;
                false
            }
        };
        let load = || -> Result<_, StoreError> {
            let mut conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            schema::configure(&conn)?;
            schema::migrate(&mut conn)?;
            let (songs, damaged) = songs::load_all(&conn)?;
            let mut index = SearchIndex::default();
            songs.iter().for_each(|s| index.put(s));
            libraries::refresh(&conn, &mut index)?;
            Ok((conn, index, damaged))
        };
        let (conn, index, damaged) = load().map_err(|e| unreadable(e.to_string()))?;
        Ok(Opened {
            store: Self {
                conn,
                path: path.to_path_buf(),
                index: Arc::new(index),
            },
            created,
            damaged,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A snapshot that can be searched on any thread.
    pub fn index(&self) -> Arc<SearchIndex> {
        Arc::clone(&self.index)
    }

    pub fn search(&self, query: &Query) -> Page {
        self.index.search(query)
    }

    /// "In your songs" (SONG-121).
    pub fn songs_with_title(&self, title: &str) -> Vec<SongId> {
        self.index.with_title(title)
    }

    /// Runs `f` in one transaction and commits only if it succeeds.
    fn write<T>(
        &mut self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    fn index_mut(&mut self) -> &mut SearchIndex {
        Arc::make_mut(&mut self.index)
    }

    fn refresh_libraries(&mut self) -> Result<(), StoreError> {
        libraries::refresh(&self.conn, Arc::make_mut(&mut self.index))
    }

    /// Finalises every statement and closes the file (needed before a rename on Windows).
    pub fn close(self) -> Result<(), StoreError> {
        self.conn.close().map_err(|(_, e)| StoreError::Sqlite(e))
    }
}

fn create(path: &Path) -> Result<(), StoreError> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    backup::private_file(path)?;
    let made = (|| {
        let mut conn = Connection::open(path)?;
        schema::configure(&conn)?;
        schema::migrate(&mut conn)
    })();
    if made.is_err() {
        // Made a moment ago; it holds no operator data.
        let _ = fs::remove_file(path);
    }
    Ok(made?)
}
