//! Songs kept by other worship programs (SONG-134 – SONG-138). Each reader turns its program's file
//! into [`Draft`]s; everything after that is shared, so a song from any of them is cleaned up,
//! checked and listed the same way.

pub(super) mod easyworship;
pub(super) mod openlp;
pub(super) mod propresenter;
mod rtf;
pub(super) mod song_list;
pub(super) mod videopsalm;

use std::collections::HashSet;
use std::io::{Cursor, Read, Write};

use rusqlite::limits::Limit;
use rusqlite::{Connection, OpenFlags};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use super::{Incoming, IncomingSong, Note, ReadOptions, SkipReason, Skipped};
use crate::model::{HymnNumber, Rights, Song};
use crate::parse::heading::label;
use crate::parse::{ParseOptions, normalise, parse};

/// Most songs taken from one database or songbook.
pub(super) const MAX_SONGS: usize = 50_000;
/// Most text one song may hold before it is read: far over any real song.
pub(super) const MAX_WORDS: usize = 1024 * 1024;

/// A verse, chorus or other part as the other program kept it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Part {
    /// "Verse 1", "Chorus" … in the other program's words. `None` when it does not say; headings
    /// inside `words` are found by the parser then.
    pub label: Option<String>,
    /// Lines split by `\n`; an empty line starts a new slide.
    pub words: String,
}

/// One song from another program, before clean-up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Draft {
    pub title: String,
    pub aliases: Vec<String>,
    pub topics: Vec<String>,
    pub authors: Vec<String>,
    pub singer: Option<String>,
    pub copyright: Option<String>,
    pub ccli_number: Option<String>,
    pub publisher: Option<String>,
    pub hymn: Option<HymnNumber>,
    /// In the order they are kept. The same label with the same words again is one part sung twice.
    pub parts: Vec<Part>,
    /// Indexes into `parts` in the order they are sung. Empty: the order of `parts`.
    pub order: Vec<usize>,
    pub notes: Vec<Note>,
}

fn tidy(s: &str) -> Option<String> {
    let t = normalise(s);
    (!t.is_empty()).then_some(t)
}

fn tidy_all(list: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.iter()
        .filter_map(|s| tidy(s))
        .filter(|s| seen.insert(s.to_lowercase()))
        .collect()
}

/// "verse 2" → "Verse 2"; a name of the operator's own is kept.
fn part_name(s: &str) -> Option<String> {
    let s = normalise(&s.replace(['[', ']'], " "));
    label(&s)
        .map(|l| l.name)
        .or_else(|| tidy(&s.chars().take(80).collect::<String>()))
}

impl Draft {
    /// The song, through the same parser as pasted words.
    pub fn finish(self, source: &str, options: &ReadOptions) -> Result<IncomingSong, SkipReason> {
        let mut notes = self.notes;
        // Distinct parts, and for each part given the distinct one it is.
        let mut names: Vec<(String, String)> = Vec::new();
        let mut is: Vec<Option<usize>> = Vec::new();
        let labelled = self.parts.iter().any(|p| p.label.is_some());
        let mut text = String::new();
        for p in &self.parts {
            let words = p.words.replace("\r\n", "\n").replace('\r', "\n");
            let words = words.trim_matches(['\n', ' ', '\t']);
            if words.is_empty() {
                is.push(None);
                continue;
            }
            if !labelled {
                is.push(None);
                text.push_str(words);
                text.push_str("\n\n");
                continue;
            }
            let name = p.label.as_deref().and_then(part_name);
            let same = names.iter().position(|(n, w)| {
                w == words
                    && name
                        .as_ref()
                        .is_none_or(|name| name.eq_ignore_ascii_case(n))
            });
            if let Some(i) = same {
                is.push(Some(i));
                continue;
            }
            let taken = |n: &str| names.iter().any(|(t, _)| t.eq_ignore_ascii_case(n));
            let base = name.unwrap_or_else(|| "Verse 1".into());
            let name = if taken(&base) {
                // Another "Verse 1" or "Chorus" with words of its own takes the next free number.
                let stem = base
                    .trim_end_matches(|c: char| c.is_ascii_digit())
                    .trim_end();
                (2..)
                    .map(|n| format!("{stem} {n}"))
                    .find(|n| {
                        !taken(n)
                            && !self.parts.iter().any(|p| {
                                p.label.as_deref().and_then(part_name).as_deref() == Some(n)
                            })
                    })
                    .unwrap_or(base)
            } else {
                base
            };
            text.push_str(&format!("[{name}]\n{words}\n\n"));
            is.push(Some(names.len()));
            names.push((name, words.to_owned()));
        }
        let parsed = parse(
            &text,
            &ParseOptions {
                lines_per_slide: options.lines_per_slide,
                extra_headings: names.iter().map(|(n, _)| n.clone()).collect(),
            },
        );
        if parsed.is_empty() {
            return Err(SkipReason::NoWords);
        }
        let title = tidy(&self.title)
            .or_else(|| parsed.title.clone())
            .unwrap_or_else(|| super::text::stem(source));
        let mut song = Song::new(&title, &parsed);
        song.aliases = tidy_all(self.aliases);
        song.aliases.retain(|a| !a.eq_ignore_ascii_case(&title));
        song.topics = tidy_all(self.topics);
        let c = &mut song.credits;
        let authors = tidy_all(self.authors);
        if !authors.is_empty() {
            c.authors = authors;
        }
        c.singer = self.singer.as_deref().and_then(tidy).or(c.singer.take());
        if let Some(t) = self.copyright.as_deref().and_then(tidy) {
            match Rights::read(&t) {
                Some(r) => c.rights = r,
                None => c.copyright = tidy(t.trim_start_matches(['\u{a9}', ' '])),
            }
        }
        let ccli = self.ccli_number.as_deref().and_then(tidy);
        c.ccli_number = ccli.filter(|n| n != "0").or(c.ccli_number.take());
        c.publisher = self
            .publisher
            .as_deref()
            .and_then(tidy)
            .or(c.publisher.take());
        c.hymn = self.hymn;
        if c.rights == Rights::NotPermitted && !options.include_not_permitted {
            return Err(SkipReason::NotPermitted);
        }
        let sung: Vec<usize> = if self.order.is_empty() {
            is.iter().flatten().copied().collect()
        } else {
            let at = |i: &usize| is.get(*i).copied().flatten();
            self.order.iter().filter_map(at).collect()
        };
        // An order the file gives is kept; without one, every part once becomes the usual order.
        let given = !self.order.is_empty() || !sung.iter().copied().eq(0..names.len());
        if labelled && given {
            let ids: Option<Vec<_>> = sung
                .iter()
                .map(|i| {
                    let (name, _) = names.get(*i)?;
                    let found = song
                        .groups()
                        .iter()
                        .find(|g| g.name.eq_ignore_ascii_case(name));
                    found.map(|g| g.id)
                })
                .collect();
            match ids {
                Some(ids) if !ids.is_empty() => {
                    song.set_order(song.default_arrangement(), &ids)?;
                }
                _ => notes.push(Note::OrderIgnored),
            }
        }
        song.check()?;
        Ok(IncomingSong {
            song,
            source: source.to_owned(),
            removed: parsed.removed,
            notes,
        })
    }

    /// Adds the song to `out`, or the reason it could not be.
    pub fn add(self, source: &str, options: &ReadOptions, out: &mut Incoming) {
        let title = tidy(&self.title);
        match self.finish(source, options) {
            Ok(s) => out.songs.push(s),
            Err(reason) => out.skipped.push(Skipped {
                source: source.to_owned(),
                title,
                reason,
            }),
        }
    }
}

fn unreadable(e: impl std::fmt::Display) -> SkipReason {
    SkipReason::Unreadable(e.to_string())
}

pub(super) fn is_sqlite(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SQLite format 3\0")
}

/// The database with the changes its program has not folded in yet, which it keeps in a `-wal` file
/// beside it while it is open. `None` when they cannot be folded in; the database is used as it is.
pub(super) fn with_changes(bytes: &[u8], changes: &[u8]) -> Option<Vec<u8>> {
    let folder = tempfile::tempdir().ok()?;
    let copy = folder.path().join("copy.db");
    std::fs::write(&copy, bytes).ok()?;
    std::fs::write(folder.path().join("copy.db-wal"), changes).ok()?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(&copy, flags).ok()?;
    db.pragma_update(None, "trusted_schema", false).ok()?;
    let busy: i64 = db
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .ok()?;
    db.close().ok()?;
    (busy == 0).then(|| std::fs::read(&copy).ok()).flatten()
}

/// Another program's database, open on a private copy that goes away with it.
pub(super) struct Database {
    // Closed before its file is removed.
    db: Connection,
    _copy: NamedTempFile,
}

impl std::ops::Deref for Database {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.db
    }
}

/// Opens a copy, read only, so the other program's own file is never changed or locked.
pub(super) fn open_database(bytes: &[u8]) -> Result<Database, SkipReason> {
    let mut bytes = bytes.to_vec();
    // A copy in WAL mode would look for a second file; what is in the main one still reads.
    if let Some(versions) = bytes.get_mut(18..20) {
        versions.fill(1);
    }
    let mut copy = NamedTempFile::new().map_err(unreadable)?;
    copy.write_all(&bytes).map_err(unreadable)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(copy.path(), flags).map_err(unreadable)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 16 * 1024 * 1024);
    db.pragma_update(None, "trusted_schema", false)
        .map_err(unreadable)?;
    Ok(Database { db, _copy: copy })
}

/// Whether `table` is a real table (never a view, which could run anything) with all `columns`.
pub(super) fn has_columns(db: &Connection, table: &str, columns: &[&str]) -> bool {
    let read = || -> rusqlite::Result<bool> {
        let real: bool = db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 \
             COLLATE NOCASE AND sql NOT LIKE 'CREATE VIRTUAL%')",
            [table],
            |r| r.get(0),
        )?;
        let mut q = db.prepare("SELECT lower(name) FROM pragma_table_info(?1)")?;
        let have = q
            .query_map([table], |r| r.get(0))?
            .collect::<rusqlite::Result<HashSet<String>>>()?;
        Ok(real && columns.iter().all(|c| have.contains(*c)))
    };
    read().unwrap_or(false)
}

/// Names of the files in a zip, or `None` when it is not one or holds too many.
pub(super) fn zip_names(bytes: &[u8]) -> Option<Vec<String>> {
    let z = ZipArchive::new(Cursor::new(bytes)).ok()?;
    (z.len() <= 10_000).then(|| z.file_names().map(str::to_owned).collect())
}

/// One file from a zip, never past `limit` whatever its header claims. EasyWorship writes a wrong
/// checksum, so with `trust_checksum` off the words are taken as they are.
pub(super) fn unzip(
    bytes: &[u8],
    name: &str,
    limit: usize,
    trust_checksum: bool,
) -> Result<Vec<u8>, SkipReason> {
    let mut z = ZipArchive::new(Cursor::new(bytes)).map_err(unreadable)?;
    let mut f = z.by_name(name).map_err(unreadable)?;
    let mut out = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match f.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) => out.extend_from_slice(chunk.get(..n).unwrap_or_default()),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                let whole = !trust_checksum && out.len() as u64 == f.size();
                return if whole { Ok(out) } else { Err(unreadable(e)) };
            }
        }
        if out.len() > limit {
            return Err(SkipReason::TooLarge);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(label: &str, words: &str) -> Part {
        Part {
            label: (!label.is_empty()).then(|| label.into()),
            words: words.into(),
        }
    }

    fn sung(s: &Song) -> Vec<String> {
        let a = s.arrangement(s.default_arrangement()).unwrap();
        let name = |o: &crate::model::Occurrence| s.group(o.group).unwrap().name.clone();
        a.items.iter().map(name).collect()
    }

    #[test]
    fn parts_order_and_credits() {
        let d = Draft {
            title: " River  Song ".into(),
            authors: vec!["Ada Obi".into(), "ada obi".into(), " ".into()],
            singer: Some("Harbour Choir".into()),
            copyright: Some("\u{a9} 2020 Test Songs".into()),
            ccli_number: Some("0".into()),
            parts: vec![
                part("verse 1", "The river runs\r\nbeside the road"),
                part("CHORUS", "Sing it over"),
                part("verse 2", "The road runs on"),
                part("Chorus", "Sing it over"),
                part("Chorus", "Sing it louder"),
                part("", "  \n"),
            ],
            ..Draft::default()
        };
        let s = d
            .clone()
            .finish("x.db", &ReadOptions::default())
            .unwrap()
            .song;
        assert_eq!(s.title, "River Song");
        assert_eq!(s.credits.authors, ["Ada Obi"]);
        assert_eq!(s.credits.singer.as_deref(), Some("Harbour Choir"));
        assert_eq!(s.credits.copyright.as_deref(), Some("2020 Test Songs"));
        assert_eq!(s.credits.ccli_number, None);
        assert_eq!(
            sung(&s),
            ["Verse 1", "Chorus", "Verse 2", "Chorus", "Chorus 2"]
        );
        let s = Draft {
            order: vec![1, 0, 1, 99],
            ..d
        }
        .finish("x.db", &ReadOptions::default())
        .unwrap()
        .song;
        assert_eq!(sung(&s), ["Chorus", "Verse 1", "Chorus"]);
        assert_eq!(s.groups().len(), 4, "a part that is not sung is kept");
    }

    #[test]
    fn a_song_without_words_says_so() {
        let mut out = Incoming::default();
        let d = Draft {
            title: "Empty".into(),
            ..Draft::default()
        };
        d.add("x.db", &ReadOptions::default(), &mut out);
        assert_eq!(out.skipped[0].reason, SkipReason::NoWords);
        assert_eq!(out.skipped[0].title.as_deref(), Some("Empty"));
    }

    #[test]
    fn opens_a_copy_of_a_database() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = Connection::open(file.path()).unwrap();
        db.pragma_update(None, "journal_mode", "wal").unwrap();
        db.execute_batch("CREATE TABLE song (title TEXT); INSERT INTO song VALUES ('River'); CREATE VIEW v AS SELECT title FROM song;")
            .unwrap();
        drop(db);
        let bytes = std::fs::read(file.path()).unwrap();
        assert!(is_sqlite(&bytes));
        let db = open_database(&bytes).unwrap();
        assert!(has_columns(&db, "song", &["title"]) && !has_columns(&db, "song", &["words"]));
        assert!(!has_columns(&db, "v", &["title"]) && !has_columns(&db, "gone", &[]));
        assert!(db.execute("DELETE FROM song", []).is_err());
        for n in [0, 16, 19, 100, 3000] {
            let _ = open_database(&bytes[..n]).map(|db| has_columns(&db, "song", &["title"]));
        }
    }
}
