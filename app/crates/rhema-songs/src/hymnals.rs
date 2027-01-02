//! The hymnals Rhema provides (docs/rewrite/11-hymn-library.md): one database with every book in
//! it, and a short notice that says which version is the latest.
//!
//! Both live in one folder. A published database is never changed; an update is a new file with a
//! new version, and the notice is replaced last. An update is checked before anything reads it.

use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::exchange::{Book, Incoming, IncomingSong};
use crate::model::Song;
use crate::store::rename;

pub const NOTICE: &str = "latest.json";
/// The copy the app keeps of the last database it brought in.
pub const LOCAL: &str = "hymnals.sqlite3";
/// The layout of the notice and the database. A newer one needs a newer Rhema.
const FORMAT: u32 = 1;
const MAX_NOTICE: u64 = 1024 * 1024;
const MAX_DATABASE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub format: u32,
    /// Goes up by one with every update.
    pub version: u32,
    /// "2026-12-31"
    pub date: String,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub books: Vec<BookLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookLine {
    pub code: String,
    pub name: String,
    pub hymns: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum HymnalError {
    #[error("Rhema can't reach its hymnals right now. Nothing was changed.")]
    Unreachable(#[source] io::Error),
    #[error("The hymnals are damaged, so nothing was changed. ({0})")]
    Damaged(String),
    #[error("These hymnals need a newer version of Rhema.")]
    TooNew,
}

fn damaged(e: impl std::fmt::Display) -> HymnalError {
    HymnalError::Damaged(e.to_string())
}

fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, HymnalError> {
    let mut out = Vec::new();
    let f = fs::File::open(path).map_err(HymnalError::Unreachable)?;
    f.take(cap + 1)
        .read_to_end(&mut out)
        .map_err(HymnalError::Unreachable)?;
    if out.len() as u64 > cap {
        return Err(damaged("it is too big"));
    }
    Ok(out)
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The latest version there is.
pub fn latest(from: &Path) -> Result<Notice, HymnalError> {
    let bytes = read_capped(&from.join(NOTICE), MAX_NOTICE)?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(damaged)?;
    // Looked at first, because the rest may have changed.
    if v.get("format").and_then(serde_json::Value::as_u64) > Some(u64::from(FORMAT)) {
        return Err(HymnalError::TooNew);
    }
    let n: Notice = serde_json::from_value(v).map_err(damaged)?;
    let plain = !n.file.starts_with('.') && !n.file.contains(['/', '\\', ':']);
    if n.file.is_empty() || !plain {
        return Err(damaged("the file name is not plain"));
    }
    Ok(n)
}

/// Brings the database of `notice` to `to`, and only if it is exactly what was published.
pub fn fetch(from: &Path, notice: &Notice, to: &Path) -> Result<(), HymnalError> {
    let bytes = read_capped(&from.join(&notice.file), MAX_DATABASE)?;
    if bytes.len() as u64 != notice.bytes || sha256(&bytes) != notice.sha256 {
        return Err(damaged("it is not the file that was published"));
    }
    let part = to.with_extension("part");
    fs::write(&part, bytes)
        .and_then(|()| rename(&part, to))
        .map_err(|e| damaged(format!("it could not be saved: {e}")))
}

fn open(path: &Path) -> Result<Connection, HymnalError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).map_err(damaged)?;
    conn.pragma_update(None, "trusted_schema", false)
        .map_err(damaged)?;
    Ok(conn)
}

/// A database that was brought in earlier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Have {
    pub version: u32,
    pub date: String,
}

pub fn have(path: &Path) -> Option<Have> {
    let conn = path.is_file().then(|| open(path).ok()).flatten()?;
    let read = |r: &rusqlite::Row<'_>| {
        Ok(Have {
            version: r.get(0)?,
            date: r.get(1)?,
        })
    };
    conn.query_row("SELECT version, date FROM about", [], read)
        .ok()
}

/// Every book, ready for [`crate::store::SongStore::import`].
pub fn read(path: &Path) -> Result<Vec<Incoming>, HymnalError> {
    let conn = open(path)?;
    let load = || -> rusqlite::Result<Vec<(String, String, Vec<String>)>> {
        let mut books = conn.prepare("SELECT code, name FROM books ORDER BY position")?;
        let mut hymns = conn.prepare("SELECT doc FROM hymns WHERE book = ?1 ORDER BY position")?;
        let books = books.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        books
            .map(|b| {
                let (code, name): (String, String) = b?;
                let docs = hymns.query_map([&code], |r| r.get(0))?;
                let docs = docs.collect::<rusqlite::Result<_>>()?;
                Ok((code, name, docs))
            })
            .collect()
    };
    let mut out = Vec::new();
    for (code, name, docs) in load().map_err(damaged)? {
        let mut songs = Vec::with_capacity(docs.len());
        for doc in docs {
            let song: Song = serde_json::from_str(&doc).map_err(damaged)?;
            song.check().map_err(damaged)?;
            songs.push(IncomingSong {
                song,
                source: name.clone(),
                removed: Vec::new(),
                notes: Vec::new(),
            });
        }
        out.push(Incoming {
            songs,
            book: Some(Book { name, code }),
            ..Incoming::default()
        });
    }
    Ok(out)
}

/// Makes the next version in `folder` from books that were read and looked at.
pub fn publish(folder: &Path, date: &str, books: &[Incoming]) -> Result<Notice, PublishError> {
    fs::create_dir_all(folder)?;
    let version = match latest(folder) {
        Ok(n) => n.version + 1,
        Err(HymnalError::Unreachable(e)) if e.kind() == io::ErrorKind::NotFound => 1,
        Err(e) => return Err(e.into()),
    };
    let file = format!("hymnals-{version}.sqlite3");
    let path = folder.join(&file);
    if path.exists() {
        return Err(PublishError::Exists(path));
    }
    let part = folder.join(format!("{file}.part"));
    match fs::remove_file(&part) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let lines = write(&part, version, date, books)?;
    let bytes = fs::read(&part)?;
    rename(&part, &path)?;
    let notice = Notice {
        format: FORMAT,
        version,
        date: date.to_owned(),
        file,
        bytes: bytes.len() as u64,
        sha256: sha256(&bytes),
        books: lines,
    };
    let part = folder.join(format!("{NOTICE}.part"));
    fs::write(&part, serde_json::to_vec_pretty(&notice)?)?;
    rename(&part, &folder.join(NOTICE))?;
    Ok(notice)
}

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error("{0} is there already; a published file is never changed")]
    Exists(PathBuf),
    #[error("a book has no name and code")]
    NoBook,
    #[error(transparent)]
    Hymnal(#[from] HymnalError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

fn write(
    path: &Path,
    version: u32,
    date: &str,
    books: &[Incoming],
) -> Result<Vec<BookLine>, PublishError> {
    let mut conn = Connection::open(path)?;
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE about (version INTEGER NOT NULL, date TEXT NOT NULL);
         CREATE TABLE books (code TEXT PRIMARY KEY, position INTEGER NOT NULL, name TEXT NOT NULL);
         CREATE TABLE hymns (
           book TEXT NOT NULL REFERENCES books (code),
           position INTEGER NOT NULL,
           number TEXT NOT NULL,
           title TEXT NOT NULL,
           doc TEXT NOT NULL,
           PRIMARY KEY (book, number));",
    )?;
    tx.execute(
        "INSERT INTO about (version, date) VALUES (?1, ?2)",
        params![version, date],
    )?;
    let mut lines = Vec::new();
    for (at, i) in books.iter().enumerate() {
        let b = i.book.as_ref().ok_or(PublishError::NoBook)?;
        tx.execute(
            "INSERT INTO books (code, position, name) VALUES (?1, ?2, ?3)",
            params![b.code, at as i64, b.name],
        )?;
        for (at, s) in i.songs.iter().enumerate() {
            let hymn = s.song.credits.hymn.as_ref().ok_or(PublishError::NoBook)?;
            tx.execute(
                "INSERT INTO hymns (book, position, number, title, doc) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![b.code, at as i64, hymn.number, s.song.title, serde_json::to_string(&s.song)?],
            )?;
        }
        lines.push(BookLine {
            code: b.code.clone(),
            name: b.name.clone(),
            hymns: i.songs.len(),
        });
    }
    tx.commit()?;
    conn.close().map_err(|(_, e)| e)?;
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchange::{ReadOptions, SourceFile, Sources, read_files};
    use crate::store::{Choices, SongStore};

    /// Words written for these tests.
    fn book(code: &str, hymns: &[(&str, &str)]) -> Incoming {
        let list: Vec<_> = hymns
            .iter()
            .map(|(n, words)| serde_json::json!({"id": n, "title": format!("Hymn {n}"), "verses": [[words]]}))
            .collect();
        let files = vec![SourceFile {
            name: "a.json".into(),
            bytes: serde_json::to_vec(&list).unwrap(),
        }];
        let book = Some(Book {
            name: format!("Book {code}"),
            code: code.into(),
        });
        let sources = Sources {
            files,
            skipped: Vec::new(),
        };
        let options = ReadOptions {
            book,
            ..ReadOptions::default()
        };
        read_files(&sources, &options).unwrap()
    }

    #[test]
    fn an_update_corrects_adds_and_keeps_what_was_edited() {
        let dir = tempfile::tempdir().unwrap();
        let (shop, local) = (dir.path().join("shop"), dir.path().join(LOCAL));
        let mut store = SongStore::open(&dir.path().join("songs.sqlite3"))
            .unwrap()
            .store;
        let pull = |store: &mut SongStore| {
            let n = latest(&shop).unwrap();
            fetch(&shop, &n, &local).unwrap();
            assert_eq!(have(&local).unwrap().version, n.version);
            let reports = read(&local).unwrap().into_iter();
            reports
                .map(|b| store.import(b, &Choices::default()).unwrap())
                .map(|r| (r.added.len(), r.updated.len(), r.unchanged, r.skipped.len()))
                .collect::<Vec<_>>()
        };

        let one = book(
            "AA",
            &[
                ("1", "Morning lamp"),
                ("2", "Evening bell"),
                ("3", "Noon tide"),
            ],
        );
        assert_eq!(publish(&shop, "2026-01-01", &[one]).unwrap().version, 1);
        assert_eq!(pull(&mut store), [(3, 0, 0, 0)]);

        let hymn = |store: &SongStore, n: &str| {
            let hit = store
                .search(&crate::search::Query::new(format!("AA {n}")))
                .hits;
            store.song(hit[0].song).unwrap()
        };
        let mut mine = hymn(&store, "2");
        mine.song.title = "Our evening bell".into();
        store.save_song(&mine.song, mine.revision).unwrap();

        let two = [
            book(
                "AA",
                &[
                    ("1", "Morning lamps"),
                    ("2", "Evening bells"),
                    ("3", "Noon tide"),
                    ("4", "Night watch"),
                ],
            ),
            book("BB", &[("1", "Another shore")]),
        ];
        assert_eq!(publish(&shop, "2026-02-01", &two).unwrap().version, 2);
        assert_eq!(pull(&mut store), [(1, 1, 1, 1), (1, 0, 0, 0)]);
        assert_eq!(hymn(&store, "2").song.title, "Our evening bell");
        assert_eq!(pull(&mut store), [(0, 0, 3, 1), (0, 0, 1, 0)]);
    }

    #[test]
    fn a_wrong_file_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (shop, local) = (dir.path().join("shop"), dir.path().join(LOCAL));
        assert!(matches!(latest(&shop), Err(HymnalError::Unreachable(_))));
        let n = publish(&shop, "2026-01-01", &[book("AA", &[("1", "Morning lamp")])]).unwrap();
        fetch(&shop, &n, &local).unwrap();
        fs::write(shop.join(&n.file), b"something else").unwrap();
        assert!(matches!(
            fetch(&shop, &n, &local),
            Err(HymnalError::Damaged(_))
        ));
        assert_eq!(read(&local).unwrap()[0].songs.len(), 1);

        let notice = |change: &dyn Fn(&mut Notice)| {
            let mut n = n.clone();
            change(&mut n);
            fs::write(shop.join(NOTICE), serde_json::to_vec(&n).unwrap()).unwrap();
            latest(&shop)
        };
        assert!(matches!(
            notice(&|n| n.format = 2),
            Err(HymnalError::TooNew)
        ));
        assert!(matches!(
            notice(&|n| n.file = "../x".into()),
            Err(HymnalError::Damaged(_))
        ));
    }
}
