//! Saving imported songs (SONG-108 – SONG-110, SONG-130, SONG-133), and collecting songs for export.
//!
//! One transaction for the whole import: a thousand hymns take one disk sync, and a crash leaves
//! the library exactly as it was.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Transaction, TransactionBehavior};

use super::{SavedSong, SongStore, StoreError, libraries, playlists, songs};
use crate::exchange::{
    Asset, Bundle, BundleEntry, BundleLibrary, BundlePlaylist, Incoming, IncomingSong, Note,
    SkipReason, Skipped, export_bundle,
};
use crate::fold::squash;
use crate::model::{
    ArrangementId, EntryId, EntryItem, LibraryId, PlaylistEntry, PlaylistId, Song, SongId,
};

/// Why the operator is asked (SONG-108).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// Songs with this title are in the library already.
    SameTitle(Vec<SongId>),
    /// The hymn was edited here since it was imported, and the file has something new.
    EditedHere(SongId),
}

/// How one incoming song stands against the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    New,
    /// The same hymn, not edited here: it is updated without asking.
    Update(SongId),
    /// The file has nothing new for this song.
    Unchanged(SongId),
    Ask(Question),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    KeepBoth,
    Replace,
    Skip,
}

/// The operator's answers. A question without an answer leaves that song out and says so.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    /// "Do this for all".
    pub for_all: Option<Choice>,
    /// By position in [`Incoming::songs`]; these win over `for_all`.
    pub each: HashMap<usize, Choice>,
}

impl Choices {
    pub fn all(choice: Choice) -> Self {
        Self {
            for_all: Some(choice),
            each: HashMap::new(),
        }
    }

    fn get(&self, at: usize) -> Option<Choice> {
        self.each.get(&at).copied().or(self.for_all)
    }
}

/// A song that was saved, with notes made while saving.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub saved: SavedSong,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: Vec<Added>,
    /// Replaced or updated.
    pub updated: Vec<Added>,
    pub unchanged: usize,
    pub skipped: Vec<Skipped>,
    pub playlists: Vec<PlaylistId>,
    /// The hymn book's library.
    pub library: Option<LibraryId>,
}

impl ImportReport {
    /// "Imported 42 songs · Skipped 3" (SONG-109).
    pub fn summary(&self) -> String {
        let n = self.added.len() + self.updated.len();
        let mut out = format!("Imported {n} {}", if n == 1 { "song" } else { "songs" });
        if self.unchanged > 0 {
            out.push_str(&format!(" · {} already up to date", self.unchanged));
        }
        if !self.skipped.is_empty() {
            out.push_str(&format!(" · Skipped {}", self.skipped.len()));
        }
        out
    }
}

/// Where an incoming song ended up, for the playlists that name it.
struct Landed {
    song: SongId,
    arrangements: HashMap<ArrangementId, ArrangementId>,
}

impl SongStore {
    /// How each incoming song stands, for the dialog. Reads only.
    pub fn review(&self, incoming: &Incoming) -> Result<Vec<Standing>, StoreError> {
        let code = match &incoming.book {
            Some(b) => libraries::spelling(&self.conn, &b.code)?,
            None => None,
        };
        let mut out = Vec::with_capacity(incoming.songs.len());
        for s in &incoming.songs {
            out.push(match &code {
                Some(c) => {
                    let mut s = s.clone();
                    use_code(&mut s.song, c);
                    self.standing(&self.conn, &s)?
                }
                None => self.standing(&self.conn, s)?,
            });
        }
        Ok(out)
    }

    fn standing(&self, conn: &Connection, s: &IncomingSong) -> Result<Standing, StoreError> {
        let mark = s.song.content_mark();
        if s.song.import_mark.as_ref() == Some(&mark)
            && let Some(h) = &s.song.credits.hymn
            && let Some(book) = &h.book
        {
            // A hymn is known by its book and number; the same title elsewhere is no clash.
            let here = songs::by_number(conn, book, &h.number)?
                .map(|id| songs::get(conn, id))
                .transpose()?
                .flatten();
            let Some(old) = here else {
                // From an archive, the same song may be here under another number.
                return Ok(match songs::get(conn, s.song.id)? {
                    Some(old) => Standing::Ask(Question::SameTitle(vec![old.song.id])),
                    None => Standing::New,
                });
            };
            let id = old.song.id;
            let same =
                old.song.import_mark.as_ref() == Some(&mark) || old.song.content_mark() == mark;
            return Ok(if same {
                Standing::Unchanged(id)
            } else if old.song.edited_since_import() == Some(false) {
                Standing::Update(id)
            } else {
                Standing::Ask(Question::EditedHere(id))
            });
        }
        if let Some(old) = songs::get(conn, s.song.id)? {
            return Ok(if old.song.content_mark() == mark {
                Standing::Unchanged(old.song.id)
            } else {
                Standing::Ask(Question::SameTitle(vec![old.song.id]))
            });
        }
        let same = self.songs_with_title(&s.song.title);
        Ok(if same.is_empty() {
            Standing::New
        } else {
            Standing::Ask(Question::SameTitle(same))
        })
    }

    /// Saves everything in one transaction. On an error nothing at all is saved.
    pub fn import(
        &mut self,
        incoming: Incoming,
        choices: &Choices,
    ) -> Result<ImportReport, StoreError> {
        let mut report = ImportReport {
            skipped: incoming.skipped,
            ..ImportReport::default()
        };
        let mut saved: Vec<Song> = Vec::new();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut landed: HashMap<SongId, Landed> = HashMap::new();
        let mut written: HashSet<SongId> = HashSet::new();
        // The code as the library spells it, which may differ in case from what was typed now.
        let book = match &incoming.book {
            Some(b) => {
                let (id, code) = libraries::book(&tx, &b.name, &b.code)?;
                report.library = Some(id);
                Some(code)
            }
            None => None,
        };
        for (at, mut s) in incoming.songs.into_iter().enumerate() {
            if let Some(code) = &book {
                use_code(&mut s.song, code);
            }
            let standing = self.standing(&tx, &s)?;
            let from = s.song.id;
            let into = match (&standing, choices.get(at)) {
                (Standing::New, _) => None,
                (Standing::Update(id), _) => Some(*id),
                (Standing::Unchanged(id), _) => {
                    report.unchanged += 1;
                    if let Some(old) = songs::get(&tx, *id)? {
                        landed.insert(from, landing(&s.song, &old.song));
                    }
                    if let Some(l) = report.library {
                        libraries::add_member(&tx, l, *id)?;
                    }
                    continue;
                }
                (Standing::Ask(_), Some(Choice::KeepBoth)) => {
                    s.song.id = SongId::new();
                    s.song.import_mark = None;
                    None
                }
                (Standing::Ask(q), Some(Choice::Replace)) => match q {
                    Question::EditedHere(id) => Some(*id),
                    Question::SameTitle(ids) => ids.first().copied(),
                },
                (Standing::Ask(q), answer) => {
                    let here = match q {
                        Question::EditedHere(id) => Some(id),
                        Question::SameTitle(ids) => ids.first(),
                    };
                    // Playlists in the file still find the song that is here.
                    if let Some(old) = here.map(|id| songs::get(&tx, *id)).transpose()?.flatten() {
                        landed.insert(from, landing(&s.song, &old.song));
                    }
                    report.skipped.push(Skipped {
                        source: s.source,
                        title: Some(s.song.title),
                        reason: match answer {
                            Some(_) => SkipReason::Chosen,
                            None => SkipReason::NeedsAnswer,
                        },
                    });
                    continue;
                }
            };
            // Two songs of one import never overwrite each other.
            let into = into.filter(|id| written.insert(*id));
            if into.is_none() && songs::get(&tx, s.song.id)?.is_some() {
                s.song.id = SongId::new();
            }
            match save(&tx, &mut s, into) {
                Ok((one, arrangements)) => {
                    landed.insert(
                        from,
                        Landed {
                            song: one.id,
                            arrangements,
                        },
                    );
                    if let Some(l) = report.library {
                        libraries::add_member(&tx, l, one.id)?;
                    }
                    let added = Added {
                        saved: one,
                        notes: s.notes,
                    };
                    if into.is_some() {
                        report.updated.push(added);
                    } else {
                        report.added.push(added);
                    }
                    saved.push(s.song);
                }
                Err(e @ (StoreError::Song(_) | StoreError::NumberTaken(_))) => {
                    report.skipped.push(Skipped {
                        source: s.source,
                        title: Some(s.song.title),
                        reason: SkipReason::Refused(e.to_string()),
                    });
                }
                Err(e) => return Err(e),
            }
        }
        let named = import_libraries(&tx, &incoming.libraries, &landed)?;
        for p in &incoming.playlists {
            report
                .playlists
                .push(import_playlist(&tx, p, &landed, &named)?);
        }
        tx.commit()?;
        let index = self.index_mut();
        saved.iter().for_each(|s| index.put(s));
        self.refresh_libraries()?;
        Ok(report)
    }

    /// Songs, playlists and libraries as a `.rhemasongs` file. Songs that a chosen playlist or
    /// library uses are included. Write the bytes with an atomic replace.
    pub fn export(
        &self,
        songs: &[SongId],
        playlists: &[PlaylistId],
        libraries: &[LibraryId],
        assets: &[Asset],
    ) -> Result<Vec<u8>, StoreError> {
        let mut ids: Vec<SongId> = songs.to_vec();
        let known = self.libraries()?;
        let mut out_libraries = Vec::new();
        for id in libraries {
            let l = known
                .iter()
                .find(|l| l.id == *id)
                .ok_or(StoreError::NotFound("library"))?;
            let mut st = self.conn.prepare_cached(
                "SELECT song_id FROM library_songs WHERE library_id = ?1 ORDER BY song_id",
            )?;
            let members: Vec<SongId> = st
                .query_map([id.to_string()], |r| super::id_at(r, 0))?
                .collect::<Result<_, _>>()?;
            ids.extend(&members);
            out_libraries.push(BundleLibrary {
                name: l.name.clone(),
                code: l.code.clone(),
                songs: members,
            });
        }
        let mut out_playlists = Vec::new();
        for id in playlists {
            let p = self.playlist(*id)?;
            let mut entries = Vec::new();
            for e in p.entries {
                entries.push(match e.item {
                    EntryItem::Song {
                        song, arrangement, ..
                    } => {
                        ids.push(song);
                        BundleEntry::Song {
                            song,
                            arrangement,
                            theme: e.theme,
                        }
                    }
                    EntryItem::Text(text) => BundleEntry::Text {
                        text,
                        theme: e.theme,
                    },
                });
            }
            let library = known.iter().find(|l| Some(l.id) == p.info.library);
            out_playlists.push(BundlePlaylist {
                name: p.info.name,
                library: library.map(|l| l.name.clone()),
                entries,
            });
        }
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(*id));
        let songs = ids
            .into_iter()
            .map(|id| Ok(self.song(id)?.song))
            .collect::<Result<Vec<_>, StoreError>>()?;
        let document = serde_json::to_vec(&Bundle::new(songs, out_libraries, out_playlists))?;
        export_bundle(&document, assets).map_err(|e| StoreError::Io(std::io::Error::other(e)))
    }
}

/// Matches arrangements by name, for a song that is not written.
fn landing(incoming: &Song, here: &Song) -> Landed {
    let arrangements = incoming
        .arrangements()
        .iter()
        .map(|a| {
            let lower = a.name.to_lowercase();
            let found = here
                .arrangements()
                .iter()
                .find(|h| h.id == a.id || h.name.to_lowercase() == lower);
            (a.id, found.map_or(here.default_arrangement(), |h| h.id))
        })
        .collect();
    Landed {
        song: here.id,
        arrangements,
    }
}

/// Writes the book code as the library spells it, without that counting as an edit.
fn use_code(song: &mut Song, code: &str) {
    if let Some(h) = &mut song.credits.hymn {
        h.book = Some(code.to_owned());
        if song.import_mark.is_some() {
            song.import_mark = Some(song.content_mark());
        }
    }
}

/// Saves a song as new, or over `into`. Over an old song, arrangements with the same name keep the
/// old id, so playlists that use them go on working.
fn save(
    tx: &Transaction<'_>,
    s: &mut IncomingSong,
    into: Option<SongId>,
) -> Result<(SavedSong, HashMap<ArrangementId, ArrangementId>), StoreError> {
    let mut map: HashMap<ArrangementId, ArrangementId> =
        s.song.arrangements.iter().map(|a| (a.id, a.id)).collect();
    let mut expected = 0;
    if let Some(id) = into {
        let old = songs::get(tx, id)?.ok_or(StoreError::NotFound("song"))?;
        expected = old.revision;
        s.song.id = id;
        let default = s.song.default_arrangement;
        for a in &mut s.song.arrangements {
            let lower = a.name.to_lowercase();
            let kept = old
                .song
                .arrangements()
                .iter()
                .find(|o| o.name.to_lowercase() == lower);
            if let Some(o) = kept {
                map.insert(a.id, o.id);
                if a.id == default {
                    s.song.default_arrangement = o.id;
                }
                a.id = o.id;
            }
        }
    }
    // A copy cannot share the number of the hymn it stands beside.
    if let Some(h) = &s.song.credits.hymn
        && let Some(b) = &h.book
        && songs::by_number(tx, b, &h.number)?.is_some_and(|id| id != s.song.id)
    {
        s.song.credits.hymn = None;
        s.notes.push(Note::NumberDropped);
    }
    Ok((songs::put(tx, &s.song, expected)?, map))
}

fn import_libraries(
    tx: &Transaction<'_>,
    list: &[BundleLibrary],
    landed: &HashMap<SongId, Landed>,
) -> Result<HashMap<String, LibraryId>, StoreError> {
    let mut out = HashMap::new();
    for l in list {
        let name = super::tidy_name(&l.name)?;
        let named = tx
            .prepare_cached("SELECT id FROM libraries WHERE name_key = ?1")?
            .query_map([name.to_lowercase()], |r| super::id_at(r, 0))?
            .next()
            .transpose()?;
        let id = match (named, l.code.as_deref().map(libraries::tidy_code)) {
            (Some(id), _) => id,
            (None, Some(Ok(code))) => {
                let same_code = tx
                    .prepare_cached("SELECT id FROM libraries WHERE code_key = ?1")?
                    .query_map([squash(&code)], |r| super::id_at(r, 0))?
                    .next()
                    .transpose()?;
                match same_code {
                    Some(id) => id,
                    None => libraries::insert(tx, &name, Some(&code))?,
                }
            }
            (None, _) => libraries::insert(tx, &name, None)?,
        };
        for s in l.songs.iter().filter_map(|s| landed.get(s)) {
            libraries::add_member(tx, id, s.song)?;
        }
        out.insert(l.name.clone(), id);
    }
    Ok(out)
}

fn import_playlist(
    tx: &Transaction<'_>,
    p: &BundlePlaylist,
    landed: &HashMap<SongId, Landed>,
    libraries: &HashMap<String, LibraryId>,
) -> Result<PlaylistId, StoreError> {
    let library = p.library.as_ref().and_then(|l| libraries.get(l)).copied();
    let id = playlists::insert(tx, &super::tidy_name(&p.name)?, library)?;
    let mut entries = Vec::new();
    for e in &p.entries {
        let (item, theme) = match e {
            BundleEntry::Text { text, theme } => {
                playlists::check_text(text)?;
                (EntryItem::Text(text.clone()), theme)
            }
            BundleEntry::Song {
                song,
                arrangement,
                theme,
            } => {
                let Some(l) = landed.get(song) else {
                    continue;
                };
                let Some(stored) = songs::get(tx, l.song)? else {
                    continue;
                };
                let known = l.arrangements.get(arrangement);
                let item = EntryItem::Song {
                    song: l.song,
                    arrangement: known
                        .copied()
                        .unwrap_or_else(|| stored.song.default_arrangement()),
                    arrangement_changed: known.is_none(),
                };
                (item, theme)
            }
        };
        entries.push(PlaylistEntry {
            id: EntryId::new(),
            item,
            theme: theme.clone(),
        });
    }
    playlists::write_entries(tx, id, &entries)?;
    Ok(id)
}
