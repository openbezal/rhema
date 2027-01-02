//! Libraries and hymn books, quick-text templates and timers (SONG-54, SONG-92, SONG-93,
//! SONG-127).

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::{SongStore, StoreError, id_at, is_unique, tidy_name};
use crate::fold::squash;
use crate::model::{
    Library, LibraryId, QuickText, SongId, Template, TemplateId, Timer, TimerId, built_in_templates,
};
use crate::search::SearchIndex;

pub(super) fn refresh(conn: &Connection, index: &mut SearchIndex) -> Result<(), StoreError> {
    let mut members: HashMap<LibraryId, HashSet<SongId>> = HashMap::new();
    let mut st = conn.prepare_cached("SELECT library_id, song_id FROM library_songs")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        members
            .entry(id_at(r, 0)?)
            .or_default()
            .insert(id_at(r, 1)?);
    }
    let mut st =
        conn.prepare_cached("SELECT code_key, name FROM libraries WHERE code_key IS NOT NULL")?;
    let books = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    index.set_libraries(members, books);
    Ok(())
}

/// "GHS": letters and digits, starting with a letter so that "GHS 202" can be read back.
pub(super) fn tidy_code(code: &str) -> Result<String, StoreError> {
    let code: String = code.split_whitespace().collect();
    let ok = (1..=12).contains(&code.chars().count())
        && code.starts_with(char::is_alphabetic)
        && code.chars().all(char::is_alphanumeric);
    if ok {
        Ok(code)
    } else {
        Err(StoreError::BadCode)
    }
}

/// A book code as the library spells it.
pub(super) fn spelling(conn: &Connection, code: &str) -> Result<Option<String>, StoreError> {
    Ok(conn
        .prepare_cached("SELECT code FROM libraries WHERE code_key = ?1")?
        .query_row([squash(code)], |r| r.get(0))
        .optional()?)
}

/// The library with this code; else the library with this name, which then gets the code; else a
/// new one.
pub(super) fn book(
    tx: &Transaction<'_>,
    name: &str,
    code: &str,
) -> Result<(LibraryId, String), StoreError> {
    let (name, code) = (tidy_name(name)?, tidy_code(code)?);
    let found = tx
        .query_row(
            "SELECT id, code FROM libraries WHERE code_key = ?1",
            [squash(&code)],
            |r| Ok((id_at(r, 0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some(found) = found {
        return Ok(found);
    }
    let named: Option<(LibraryId, Option<String>)> = tx
        .query_row(
            "SELECT id, code FROM libraries WHERE name_key = ?1",
            [name.to_lowercase()],
            |r| Ok((id_at(r, 0)?, r.get(1)?)),
        )
        .optional()?;
    match named {
        Some((_, Some(_))) => Err(StoreError::NameTaken),
        Some((id, None)) => {
            tx.execute(
                "UPDATE libraries SET code = ?2, code_key = ?3 WHERE id = ?1",
                params![id.to_string(), code, squash(&code)],
            )?;
            Ok((id, code))
        }
        None => Ok((insert(tx, &name, Some(&code))?, code)),
    }
}

pub(super) fn insert(
    tx: &Transaction<'_>,
    name: &str,
    code: Option<&str>,
) -> Result<LibraryId, StoreError> {
    let id = LibraryId::new();
    if let Some(c) = code {
        let taken = tx
            .prepare("SELECT 1 FROM libraries WHERE code_key = ?1")?
            .exists([squash(c)])?;
        if taken {
            return Err(StoreError::CodeTaken(c.to_owned()));
        }
    }
    tx.execute(
        "INSERT INTO libraries (id, name, name_key, code, code_key) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id.to_string(),
            name,
            name.to_lowercase(),
            code,
            code.map(squash)
        ],
    )
    .map_err(name_taken)?;
    Ok(id)
}

fn name_taken(e: rusqlite::Error) -> StoreError {
    if is_unique(&e) {
        StoreError::NameTaken
    } else {
        StoreError::Sqlite(e)
    }
}

pub(super) fn add_member(
    tx: &Transaction<'_>,
    library: LibraryId,
    song: SongId,
) -> Result<(), StoreError> {
    tx.prepare_cached("INSERT OR IGNORE INTO library_songs (library_id, song_id) VALUES (?1, ?2)")?
        .execute([library.to_string(), song.to_string()])?;
    Ok(())
}

/// A statement that must touch exactly one row.
fn one(changed: usize, what: &'static str) -> Result<(), StoreError> {
    if changed == 1 {
        Ok(())
    } else {
        Err(StoreError::NotFound(what))
    }
}

impl SongStore {
    /// Libraries and hymn books by name.
    pub fn libraries(&self) -> Result<Vec<Library>, StoreError> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, name, code,
               (SELECT COUNT(*) FROM library_songs WHERE library_id = libraries.id)
             FROM libraries ORDER BY name_key",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Library {
                id: id_at(r, 0)?,
                name: r.get(1)?,
                code: r.get(2)?,
                songs: usize::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn create_library(
        &mut self,
        name: &str,
        code: Option<&str>,
    ) -> Result<LibraryId, StoreError> {
        let name = tidy_name(name)?;
        let code = code.map(tidy_code).transpose()?;
        let id = self.write(|tx| insert(tx, &name, code.as_deref()))?;
        self.refresh_libraries()?;
        Ok(id)
    }

    pub fn rename_library(&mut self, id: LibraryId, name: &str) -> Result<(), StoreError> {
        let name = tidy_name(name)?;
        self.write(|tx| {
            let n = tx
                .execute(
                    "UPDATE libraries SET name = ?2, name_key = ?3 WHERE id = ?1",
                    params![id.to_string(), name, name.to_lowercase()],
                )
                .map_err(name_taken)?;
            one(n, "library")
        })?;
        self.refresh_libraries()
    }

    /// Deletes the collection only: its songs and playlists stay (SONG-54).
    pub fn delete_library(&mut self, id: LibraryId) -> Result<(), StoreError> {
        self.write(|tx| {
            let n = tx.execute("DELETE FROM libraries WHERE id = ?1", [id.to_string()])?;
            one(n, "library")
        })?;
        self.refresh_libraries()
    }

    pub fn add_to_library(&mut self, library: LibraryId, song: SongId) -> Result<(), StoreError> {
        self.write(|tx| {
            for (sql, id, what) in [
                (
                    "SELECT 1 FROM libraries WHERE id = ?1",
                    library.to_string(),
                    "library",
                ),
                (
                    "SELECT 1 FROM songs WHERE id = ?1",
                    song.to_string(),
                    "song",
                ),
            ] {
                if !tx.prepare_cached(sql)?.exists([id])? {
                    return Err(StoreError::NotFound(what));
                }
            }
            add_member(tx, library, song)
        })?;
        self.refresh_libraries()
    }

    /// Never deletes the song.
    pub fn remove_from_library(
        &mut self,
        library: LibraryId,
        song: SongId,
    ) -> Result<(), StoreError> {
        self.write(|tx| {
            tx.execute(
                "DELETE FROM library_songs WHERE library_id = ?1 AND song_id = ?2",
                [library.to_string(), song.to_string()],
            )?;
            Ok(())
        })?;
        self.refresh_libraries()
    }

    // --- quick-text templates ---

    /// The built-ins, then the operator's own.
    pub fn templates(&self) -> Result<Vec<Template>, StoreError> {
        let mut out = built_in_templates();
        let mut st = self
            .conn
            .prepare_cached("SELECT id, name, words, caption FROM templates ORDER BY rowid")?;
        let rows = st.query_map([], |r| {
            Ok(Template {
                id: Some(id_at(r, 0)?),
                name: r.get(1)?,
                text: QuickText {
                    words: r.get(2)?,
                    caption: r.get(3)?,
                },
            })
        })?;
        for t in rows {
            out.push(t?);
        }
        Ok(out)
    }

    pub fn add_template(&mut self, name: &str, text: &QuickText) -> Result<TemplateId, StoreError> {
        let name = tidy_name(name)?;
        super::playlists::check_text(text)?;
        let id = TemplateId::new();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO templates (id, name, words, caption) VALUES (?1, ?2, ?3, ?4)",
                params![id.to_string(), name, text.words, text.caption],
            )?;
            Ok(id)
        })
    }

    pub fn delete_template(&mut self, id: TemplateId) -> Result<(), StoreError> {
        self.write(|tx| {
            let n = tx.execute("DELETE FROM templates WHERE id = ?1", [id.to_string()])?;
            one(n, "quick text")
        })
    }

    // --- timers ---

    pub fn timers(&self) -> Result<Vec<Timer>, StoreError> {
        let mut st = self
            .conn
            .prepare_cached("SELECT doc FROM timers ORDER BY position, rowid")?;
        let docs: Vec<String> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        docs.iter().map(|d| Ok(serde_json::from_str(d)?)).collect()
    }

    /// Adds or changes a timer.
    pub fn save_timer(&mut self, timer: &Timer) -> Result<(), StoreError> {
        let timer = Timer {
            name: tidy_name(&timer.name)?,
            ..timer.clone()
        };
        let doc = serde_json::to_string(&timer)?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO timers (id, position, doc)
                 VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM timers), ?2)
                 ON CONFLICT (id) DO UPDATE SET doc = excluded.doc",
                params![timer.id.to_string(), doc],
            )?;
            Ok(())
        })
    }

    pub fn delete_timer(&mut self, id: TimerId) -> Result<(), StoreError> {
        self.write(|tx| {
            let n = tx.execute("DELETE FROM timers WHERE id = ?1", [id.to_string()])?;
            one(n, "timer")
        })
    }
}
