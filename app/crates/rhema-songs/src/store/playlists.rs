//! Playlists (SONG-45 – SONG-49, SONG-113). Every edit is saved at once; Undo is putting back what
//! an edit returned.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use super::{SongStore, StoreError, id_at, now_ms, tidy_name};
use crate::model::{
    ArrangementId, EntryId, EntryItem, LibraryId, Playlist, PlaylistEntry, PlaylistId,
    PlaylistInfo, QuickText, Song, SongId, limits,
};
use crate::run::{RunSlide, run_playlist};

/// What [`SongStore::restore_entry`] needs to undo a removal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedEntry {
    pub playlist: PlaylistId,
    pub index: usize,
    pub entry: PlaylistEntry,
}

pub(super) fn check_text(t: &QuickText) -> Result<(), StoreError> {
    use crate::model::SongError;
    let caption = t.caption.as_deref().unwrap_or_default();
    if t.words.trim().is_empty() && caption.trim().is_empty() {
        return Err(StoreError::NoWords);
    }
    for (what, s, limit) in [
        ("The text", t.words.as_str(), limits::SLIDE_CHARS),
        ("The caption", caption, limits::CAPTION_CHARS),
    ] {
        let actual = s.chars().count();
        if actual > limit {
            return Err(StoreError::Song(SongError::TooLong {
                what: what.into(),
                actual,
                limit,
            }));
        }
    }
    Ok(())
}

pub(super) fn info_row(r: &Row<'_>) -> rusqlite::Result<PlaylistInfo> {
    let library = r
        .get::<_, Option<String>>(1)?
        .is_some()
        .then(|| id_at(r, 1))
        .transpose()?;
    Ok(PlaylistInfo {
        id: id_at(r, 0)?,
        library,
        name: r.get(2)?,
    })
}

fn entry_row(r: &Row<'_>) -> rusqlite::Result<PlaylistEntry> {
    let item = if r.get::<_, Option<String>>(1)?.is_some() {
        EntryItem::Song {
            song: id_at(r, 1)?,
            arrangement: id_at(r, 2)?,
            arrangement_changed: r.get(3)?,
        }
    } else {
        EntryItem::Text(QuickText {
            words: r.get(4)?,
            caption: r.get(5)?,
        })
    };
    Ok(PlaylistEntry {
        id: id_at(r, 0)?,
        item,
        theme: r.get(6)?,
    })
}

pub(super) fn entries(conn: &Connection, id: PlaylistId) -> Result<Vec<PlaylistEntry>, StoreError> {
    let mut st = conn.prepare_cached(
        "SELECT id, song_id, arrangement_id, arrangement_changed, words, caption, theme
         FROM playlist_entries WHERE playlist_id = ?1 ORDER BY position, rowid",
    )?;
    let rows = st.query_map([id.to_string()], entry_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Writes the whole order again. Playlists are short, and one simple path is easy to trust.
pub(super) fn write_entries(
    tx: &Transaction<'_>,
    id: PlaylistId,
    list: &[PlaylistEntry],
) -> Result<(), StoreError> {
    tx.execute(
        "DELETE FROM playlist_entries WHERE playlist_id = ?1",
        [id.to_string()],
    )?;
    let mut st = tx.prepare_cached(
        "INSERT INTO playlist_entries (id, playlist_id, position, song_id, arrangement_id,
           arrangement_changed, words, caption, theme)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    for (e, at) in list.iter().zip(0_i64..) {
        let (song, arrangement, changed, words, caption) = match &e.item {
            EntryItem::Song {
                song,
                arrangement,
                arrangement_changed,
            } => (
                Some(song.to_string()),
                Some(arrangement.to_string()),
                *arrangement_changed,
                None,
                None,
            ),
            EntryItem::Text(t) => (None, None, false, Some(&t.words), t.caption.as_ref()),
        };
        st.execute(params![
            e.id.to_string(),
            id.to_string(),
            at,
            song,
            arrangement,
            changed,
            words,
            caption,
            e.theme
        ])?;
    }
    Ok(())
}

pub(super) fn insert(
    tx: &Transaction<'_>,
    name: &str,
    library: Option<LibraryId>,
) -> Result<PlaylistId, StoreError> {
    let id = PlaylistId::new();
    tx.execute(
        "INSERT INTO playlists (id, library_id, name, created) VALUES (?1, ?2, ?3, ?4)",
        params![
            id.to_string(),
            library.map(|l| l.to_string()),
            name,
            now_ms()
        ],
    )?;
    Ok(id)
}

fn exists(conn: &Connection, id: PlaylistId) -> Result<(), StoreError> {
    let found = conn
        .prepare_cached("SELECT 1 FROM playlists WHERE id = ?1")?
        .exists([id.to_string()])?;
    if found {
        Ok(())
    } else {
        Err(StoreError::NotFound("playlist"))
    }
}

impl SongStore {
    /// Playlists of one library, or every playlist.
    pub fn playlists(&self, library: Option<LibraryId>) -> Result<Vec<PlaylistInfo>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, library_id, name FROM playlists
             WHERE ?1 IS NULL OR library_id = ?1 ORDER BY created, rowid",
        )?;
        let rows = st.query_map([library.map(|l| l.to_string())], info_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn playlist(&self, id: PlaylistId) -> Result<Playlist, StoreError> {
        let info = self
            .conn
            .query_row(
                "SELECT id, library_id, name FROM playlists WHERE id = ?1",
                [id.to_string()],
                info_row,
            )
            .optional()?
            .ok_or(StoreError::NotFound("playlist"))?;
        Ok(Playlist {
            info,
            entries: entries(&self.conn, id)?,
        })
    }

    pub fn create_playlist(
        &mut self,
        name: &str,
        library: Option<LibraryId>,
    ) -> Result<PlaylistId, StoreError> {
        let name = tidy_name(name)?;
        self.write(|tx| insert(tx, &name, library))
    }

    pub fn rename_playlist(&mut self, id: PlaylistId, name: &str) -> Result<(), StoreError> {
        let name = tidy_name(name)?;
        self.write(|tx| {
            exists(tx, id)?;
            tx.execute(
                "UPDATE playlists SET name = ?2 WHERE id = ?1",
                params![id.to_string(), name],
            )?;
            Ok(())
        })
    }

    /// A copy with entry ids of its own.
    pub fn duplicate_playlist(
        &mut self,
        id: PlaylistId,
        name: &str,
    ) -> Result<PlaylistId, StoreError> {
        let name = tidy_name(name)?;
        let from = self.playlist(id)?;
        self.write(|tx| {
            let new = insert(tx, &name, from.info.library)?;
            let list: Vec<PlaylistEntry> = from
                .entries
                .into_iter()
                .map(|e| PlaylistEntry {
                    id: EntryId::new(),
                    ..e
                })
                .collect();
            write_entries(tx, new, &list)?;
            Ok(new)
        })
    }

    pub fn delete_playlist(&mut self, id: PlaylistId) -> Result<(), StoreError> {
        self.write(|tx| {
            exists(tx, id)?;
            tx.execute("DELETE FROM playlists WHERE id = ?1", [id.to_string()])?;
            Ok(())
        })
    }

    /// Reads, changes and writes one playlist's entries in a single transaction.
    fn edit<T>(
        &mut self,
        id: PlaylistId,
        f: impl FnOnce(&mut Vec<PlaylistEntry>, &Transaction<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.write(|tx| {
            exists(tx, id)?;
            let mut list = entries(tx, id)?;
            let out = f(&mut list, tx)?;
            write_entries(tx, id, &list)?;
            Ok(out)
        })
    }

    /// Adds a song at the end, or at `index`. Without an arrangement it gets the song's default.
    pub fn add_song_entry(
        &mut self,
        playlist: PlaylistId,
        song: SongId,
        arrangement: Option<ArrangementId>,
        index: Option<usize>,
    ) -> Result<EntryId, StoreError> {
        let stored = self.song(song)?.song;
        let arrangement = match arrangement {
            Some(a) => {
                stored
                    .arrangement(a)
                    .ok_or(StoreError::NotFound("arrangement"))?
                    .id
            }
            None => stored.default_arrangement(),
        };
        let item = EntryItem::Song {
            song,
            arrangement,
            arrangement_changed: false,
        };
        self.add_entry(playlist, item, index)
    }

    pub fn add_text_entry(
        &mut self,
        playlist: PlaylistId,
        text: QuickText,
        index: Option<usize>,
    ) -> Result<EntryId, StoreError> {
        check_text(&text)?;
        self.add_entry(playlist, EntryItem::Text(text), index)
    }

    fn add_entry(
        &mut self,
        playlist: PlaylistId,
        item: EntryItem,
        index: Option<usize>,
    ) -> Result<EntryId, StoreError> {
        let id = EntryId::new();
        self.edit(playlist, |list, _| {
            let at = index.unwrap_or(list.len()).min(list.len());
            list.insert(
                at,
                PlaylistEntry {
                    id,
                    item,
                    theme: None,
                },
            );
            Ok(id)
        })
    }

    pub fn move_entry(
        &mut self,
        playlist: PlaylistId,
        entry: EntryId,
        to: usize,
    ) -> Result<(), StoreError> {
        self.edit(playlist, |list, _| {
            let at = find(list, entry)?;
            let e = list.remove(at);
            list.insert(to.min(list.len()), e);
            Ok(())
        })
    }

    pub fn remove_entry(
        &mut self,
        playlist: PlaylistId,
        entry: EntryId,
    ) -> Result<RemovedEntry, StoreError> {
        self.edit(playlist, |list, _| {
            let index = find(list, entry)?;
            Ok(RemovedEntry {
                playlist,
                index,
                entry: list.remove(index),
            })
        })
    }

    /// Undo for [`Self::remove_entry`]: the same entry id, so Live and Preview still know it.
    pub fn restore_entry(&mut self, removed: RemovedEntry) -> Result<(), StoreError> {
        self.edit(removed.playlist, |list, tx| {
            if list.iter().any(|e| e.id == removed.entry.id) {
                return Ok(());
            }
            if let EntryItem::Song { song, .. } = &removed.entry.item
                && super::songs::get(tx, *song)?.is_none()
            {
                return Err(StoreError::NotFound("song"));
            }
            list.insert(removed.index.min(list.len()), removed.entry);
            Ok(())
        })
    }

    pub fn set_entry_arrangement(
        &mut self,
        playlist: PlaylistId,
        entry: EntryId,
        new: ArrangementId,
    ) -> Result<(), StoreError> {
        self.edit(playlist, |list, tx| {
            let at = find(list, entry)?;
            let Some(EntryItem::Song {
                song,
                arrangement,
                arrangement_changed,
            }) = list.get_mut(at).map(|e| &mut e.item)
            else {
                return Err(StoreError::NotFound("song"));
            };
            let stored = super::songs::get(tx, *song)?.ok_or(StoreError::NotFound("song"))?;
            if stored.song.arrangement(new).is_none() {
                return Err(StoreError::NotFound("arrangement"));
            }
            *arrangement = new;
            *arrangement_changed = false;
            Ok(())
        })
    }

    pub fn set_entry_theme(
        &mut self,
        playlist: PlaylistId,
        entry: EntryId,
        theme: Option<String>,
    ) -> Result<(), StoreError> {
        self.edit(playlist, |list, _| {
            let at = find(list, entry)?;
            if let Some(e) = list.get_mut(at) {
                e.theme = theme;
            }
            Ok(())
        })
    }

    /// The operator opened the entry: "Arrangement changed" goes away (SONG-113).
    pub fn acknowledge_entry(
        &mut self,
        playlist: PlaylistId,
        entry: EntryId,
    ) -> Result<(), StoreError> {
        self.edit(playlist, |list, _| {
            let at = find(list, entry)?;
            if let Some(EntryItem::Song {
                arrangement_changed,
                ..
            }) = list.get_mut(at).map(|e| &mut e.item)
            {
                *arrangement_changed = false;
            }
            Ok(())
        })
    }

    /// The whole playlist as slides, each song at its latest saved revision.
    pub fn run_playlist(&self, id: PlaylistId) -> Result<Vec<RunSlide>, StoreError> {
        let playlist = self.playlist(id)?;
        let mut songs: std::collections::HashMap<SongId, Song> = std::collections::HashMap::new();
        for e in &playlist.entries {
            if let EntryItem::Song { song, .. } = &e.item
                && !songs.contains_key(song)
            {
                songs.insert(*song, self.song(*song)?.song);
            }
        }
        Ok(run_playlist(&playlist, |id| songs.get(&id)))
    }
}

fn find(list: &[PlaylistEntry], id: EntryId) -> Result<usize, StoreError> {
    list.iter()
        .position(|e| e.id == id)
        .ok_or(StoreError::NotFound("playlist entry"))
}
