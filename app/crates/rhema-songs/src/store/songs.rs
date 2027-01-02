//! Songs and their revisions (SONG-54, SONG-112, SONG-113).

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::{DamagedSong, SongStore, StoreError, id_at, is_unique, now_ms, to_i64, to_u64};
use crate::fold::squash;
use crate::model::{PlaylistInfo, Song, SongId};

/// Revisions kept per song, the current one included.
pub const KEEP_REVISIONS: u32 = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredSong {
    pub song: Song,
    pub revision: u64,
    /// Unix time in milliseconds.
    pub saved_at: i64,
}

/// Sent only after commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedSong {
    pub id: SongId,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision {
    pub revision: u64,
    pub saved_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedSong {
    pub title: String,
    pub removed_from: Vec<PlaylistInfo>,
}

fn read(doc: &str) -> Result<Song, StoreError> {
    let song: Song = serde_json::from_str(doc)?;
    song.check()?;
    Ok(song)
}

pub(super) fn load_all(conn: &Connection) -> Result<(Vec<Song>, Vec<DamagedSong>), StoreError> {
    let mut st = conn.prepare("SELECT id, title, doc FROM songs")?;
    let mut rows = st.query([])?;
    let (mut songs, mut damaged) = (Vec::new(), Vec::new());
    while let Some(r) = rows.next()? {
        let (id, title): (String, String) = (r.get(0)?, r.get(1)?);
        let doc: String = r.get(2)?;
        match read(&doc) {
            Ok(s) if s.id.to_string() == id => songs.push(s),
            Ok(_) => damaged.push(DamagedSong {
                id,
                title,
                reason: "it is stored under another song's id".into(),
            }),
            Err(e) => damaged.push(DamagedSong {
                id,
                title,
                reason: e.to_string(),
            }),
        }
    }
    Ok((songs, damaged))
}

pub(super) fn get(conn: &Connection, id: SongId) -> Result<Option<StoredSong>, StoreError> {
    let row = conn
        .prepare_cached("SELECT doc, revision, saved_at FROM songs WHERE id = ?1")?
        .query_row([id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .optional()?;
    row.map(|(doc, revision, saved_at)| {
        Ok(StoredSong {
            song: read(&doc)?,
            revision: to_u64(revision),
            saved_at,
        })
    })
    .transpose()
}

/// Writes one song as a new revision. `expected` is the revision it was edited from, 0 for a new
/// song.
pub(super) fn put(
    tx: &Transaction<'_>,
    song: &Song,
    expected: u64,
) -> Result<SavedSong, StoreError> {
    song.check()?;
    let id = song.id.to_string();
    let actual: i64 = tx
        .prepare_cached("SELECT revision FROM songs WHERE id = ?1")?
        .query_row([&id], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    if to_u64(actual) != expected {
        return Err(StoreError::Stale {
            expected,
            actual: to_u64(actual),
        });
    }
    let old = if actual > 0 { get(tx, song.id)? } else { None };
    let revision = expected + 1;
    let doc = serde_json::to_string(song)?;
    let hymn = song.credits.hymn.as_ref();
    let book = hymn.and_then(|h| h.book.as_deref()).map(squash);
    let number = hymn.map(|h| squash(&h.number));
    let at = now_ms();
    tx.prepare_cached(
        "INSERT INTO songs (id, title, book_key, number_key, revision, saved_at, doc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET title = excluded.title, book_key = excluded.book_key,
           number_key = excluded.number_key, revision = excluded.revision,
           saved_at = excluded.saved_at, doc = excluded.doc",
    )?
    .execute(params![
        id,
        song.title,
        book,
        number,
        to_i64(revision),
        at,
        doc
    ])
    .map_err(|e| match hymn {
        Some(h) if is_unique(&e) => StoreError::NumberTaken(h.label()),
        _ => StoreError::Sqlite(e),
    })?;
    tx.prepare_cached(
        "INSERT INTO song_revisions (song_id, revision, saved_at, doc) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![id, to_i64(revision), at, doc])?;
    tx.prepare_cached("DELETE FROM song_revisions WHERE song_id = ?1 AND revision <= ?2")?
        .execute(params![id, to_i64(revision) - i64::from(KEEP_REVISIONS)])?;
    if let Some(old) = old {
        flag_entries(tx, &old.song, song)?;
    }
    Ok(SavedSong {
        id: song.id,
        revision,
    })
}

/// SONG-113: entries whose arrangement lost a group, or is gone, are marked until opened. An
/// automatic arrangement simply follows the song and is not marked.
fn flag_entries(tx: &Transaction<'_>, old: &Song, new: &Song) -> Result<(), StoreError> {
    // By name, which is what a group is known by: an imported replacement numbers its groups anew.
    let alive: HashSet<String> = new.groups().iter().map(|g| g.name.to_lowercase()).collect();
    let name = |id| old.group(id).map(|g| g.name.to_lowercase());
    for a in old.arrangements() {
        let gone = new.arrangement(a.id).is_none();
        let lost = !a.automatic
            && a.items
                .iter()
                .any(|o| name(o.group).is_some_and(|n| !alive.contains(&n)));
        if gone || lost {
            let to = if gone {
                new.default_arrangement()
            } else {
                a.id
            };
            tx.prepare_cached(
                "UPDATE playlist_entries SET arrangement_changed = 1, arrangement_id = ?3
                 WHERE song_id = ?1 AND arrangement_id = ?2",
            )?
            .execute(params![
                new.id.to_string(),
                a.id.to_string(),
                to.to_string()
            ])?;
        }
    }
    Ok(())
}

impl SongStore {
    pub fn song(&self, id: SongId) -> Result<StoredSong, StoreError> {
        get(&self.conn, id)?.ok_or(StoreError::NotFound("song"))
    }

    /// Saves a song as a new revision. `expected` is the revision the edit started from (0 for a
    /// new song); if the stored song has moved on, nothing is written.
    pub fn save_song(&mut self, song: &Song, expected: u64) -> Result<SavedSong, StoreError> {
        let saved = self.write(|tx| put(tx, song, expected))?;
        self.index_mut().put(song);
        Ok(saved)
    }

    /// The kept revisions, newest first; the first is the current one.
    pub fn history(&self, id: SongId) -> Result<Vec<Revision>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT revision, saved_at FROM song_revisions WHERE song_id = ?1 ORDER BY revision DESC",
        )?;
        let rows = st.query_map([id.to_string()], |r| {
            Ok(Revision {
                revision: to_u64(r.get(0)?),
                saved_at: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn song_at(&self, id: SongId, revision: u64) -> Result<Song, StoreError> {
        let doc: Option<String> = self
            .conn
            .query_row(
                "SELECT doc FROM song_revisions WHERE song_id = ?1 AND revision = ?2",
                params![id.to_string(), to_i64(revision)],
                |r| r.get(0),
            )
            .optional()?;
        read(&doc.ok_or(StoreError::NotFound("version"))?)
    }

    /// Restoring an old version is a new save, so it can be undone the same way.
    pub fn restore_revision(&mut self, id: SongId, revision: u64) -> Result<SavedSong, StoreError> {
        let old = self.song_at(id, revision)?;
        let now = self.song(id)?.revision;
        self.save_song(&old, now)
    }

    /// The playlists a song is in, for the delete question (SONG-54).
    pub fn used_in(&self, id: SongId) -> Result<Vec<PlaylistInfo>, StoreError> {
        used_in(&self.conn, id)
    }

    /// Deletes a song and its playlist entries. Refused while one of its slides is on air.
    pub fn delete_song(
        &mut self,
        id: SongId,
        on_air: Option<SongId>,
    ) -> Result<DeletedSong, StoreError> {
        if on_air == Some(id) {
            return Err(StoreError::OnAir);
        }
        let deleted = self.write(|tx| {
            let title: Option<String> = tx
                .query_row(
                    "SELECT title FROM songs WHERE id = ?1",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            let title = title.ok_or(StoreError::NotFound("song"))?;
            let removed_from = used_in(tx, id)?;
            tx.execute("DELETE FROM songs WHERE id = ?1", [id.to_string()])?;
            Ok(DeletedSong {
                title,
                removed_from,
            })
        })?;
        self.index_mut().remove(id);
        self.refresh_libraries()?;
        Ok(deleted)
    }

    /// Splits every song that follows the default again (SONG-22). One transaction; songs whose
    /// slides do not change get no new revision. Returns how many changed.
    pub fn resplit_all(&mut self, default_lines: u8) -> Result<usize, StoreError> {
        let (songs, _) = load_all(&self.conn)?;
        let mut changed = Vec::new();
        for mut s in songs {
            if s.lines_per_slide.is_none() && s.resplit(default_lines) {
                changed.push(s);
            }
        }
        self.write(|tx| {
            for s in &changed {
                let now = get(tx, s.id)?.ok_or(StoreError::NotFound("song"))?.revision;
                put(tx, s, now)?;
            }
            Ok(())
        })?;
        let index = self.index_mut();
        changed.iter().for_each(|s| index.put(s));
        Ok(changed.len())
    }
}

fn used_in(conn: &Connection, id: SongId) -> Result<Vec<PlaylistInfo>, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT id, library_id, name FROM playlists p
         WHERE EXISTS (SELECT 1 FROM playlist_entries e WHERE e.playlist_id = p.id AND e.song_id = ?1)
         ORDER BY created, name",
    )?;
    let rows = st.query_map([id.to_string()], super::playlists::info_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The song holding a hymn number, by folded book code and number.
pub(super) fn by_number(
    conn: &Connection,
    book: &str,
    number: &str,
) -> Result<Option<SongId>, StoreError> {
    Ok(conn
        .prepare_cached("SELECT id FROM songs WHERE book_key = ?1 AND number_key = ?2")?
        .query_row([squash(book), squash(number)], |r| id_at(r, 0))
        .optional()?)
}
