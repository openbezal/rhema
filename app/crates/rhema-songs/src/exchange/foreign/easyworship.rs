//! EasyWorship: the 6 and 7 song database (`Songs.db` with `SongWords.db`), 6 and 7 schedules
//! (`.ewsx`) and 2009 and older schedules (`.ews`).
//!
//! Queries name no index, order or text comparison: EasyWorship sorts by a collation SQLite does
//! not have. They have no filter either, so that `LIMIT` caps the rows a damaged file can yield.

mod old;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, Row};

use super::super::text::decode_windows;
use super::super::{Incoming, MAX_BUNDLE, ReadOptions, SkipReason, Skipped};
use super::{
    Draft, MAX_SONGS, MAX_WORDS, Part, has_columns, open_database, rtf, unreadable, unzip,
};
use crate::parse::split_authors;

pub use old::{is_old_schedule, read_old_schedule};

/// Most rows looked at in a table that is not a list of songs.
const MAX_ROWS: usize = 500_000;
/// Titles, names and copyright lines longer than this are damage.
const MAX_FIELD: usize = 4_096;

/// Whether this is `Songs.db`.
pub fn is_songs(db: &Connection) -> bool {
    has_columns(db, "song", &["title", "author", "copyright"])
}

/// Whether this is `SongWords.db`.
pub fn is_words(db: &Connection) -> bool {
    has_columns(db, "word", &["song_id", "words"])
}

/// `Songs.db`, with `SongWords.db` when it was found.
pub fn read_database(
    songs: &Connection,
    words: Option<&Connection>,
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    let words = words.ok_or(SkipReason::NeedsSongWords)?;
    let (mut texts, words_read) = read_texts(words, "word", "song_id", "words", |_| true);
    let mut any = false;
    let sql = format!(
        "SELECT rowid, {}, {}, {}, {}, {}, {} FROM song NOT INDEXED",
        field(songs, "song", "title"),
        field(songs, "song", "author"),
        field(songs, "song", "copyright"),
        field(songs, "song", "administrator"),
        field(songs, "song", "vendor_id"),
        field(songs, "song", "reference_number"),
    );
    let songs_read = each_row(songs, &sql, MAX_SONGS, |r| {
        any = true;
        let mut song = draft(r)?;
        // Songs that came with the program have 0 or 1 here; the operator's own reference is next.
        song.ccli_number = ccli(&text_at(r, 5)?).or(ccli(&text_at(r, 6)?));
        let rtf = integer(r.get_ref(0)?).and_then(|id| texts.remove(&id));
        let parts = rtf.map_or(Ok(Vec::new()), |t| Ok(vec![part(&t?)?]));
        add(song, parts, name, options, out);
        Ok(())
    });
    songs_read.and(words_read)?;
    if any {
        Ok(())
    } else {
        Err(SkipReason::NoWords)
    }
}

/// Whether a zip with these files is an `.ewsx` schedule.
pub fn is_schedule_zip(names: &[String]) -> bool {
    names.iter().any(|n| n == "main.db")
}

pub fn read_schedule_zip(
    bytes: &[u8],
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    let db = open_database(&unzip(bytes, "main.db", MAX_BUNDLE, false)?)?;
    let known = has_columns(&db, "presentation", &["presentation_type", "title"])
        && has_columns(&db, "slide", &["presentation_id", "order_index"])
        && has_columns(
            &db,
            "element",
            &[
                "slide_id",
                "element_type",
                "element_style_type",
                "foreground_resource_id",
            ],
        )
        && has_columns(&db, "resource_text", &["resource_id", "rtf"]);
    if !known {
        return Err(SkipReason::UnknownFormat);
    }

    // Place in the schedule, id, song.
    let mut songs: Vec<(i64, i64, Draft)> = Vec::new();
    let sql = format!(
        "SELECT rowid, {}, {}, {}, {}, {}, presentation_type, {} FROM presentation NOT INDEXED",
        field(&db, "presentation", "title"),
        field(&db, "presentation", "author"),
        field(&db, "presentation", "copyright"),
        field(&db, "presentation", "administrator"),
        field(&db, "presentation", "reference_number"),
        field(&db, "presentation", "order_index"),
    );
    let songs_read = each_row(&db, &sql, MAX_SONGS, |r| {
        if let (Some(id), Some(6)) = (integer(r.get_ref(0)?), integer(r.get_ref(6)?)) {
            let mut song = draft(r)?;
            song.ccli_number = ccli(&text_at(r, 5)?);
            songs.push((integer(r.get_ref(7)?).unwrap_or(i64::MAX), id, song));
        }
        Ok(())
    });

    // Slide → its words, and song → its slides with their places.
    let mut shown: HashMap<i64, Vec<i64>> = HashMap::new();
    let elements_read = each_row(
        &db,
        "SELECT slide_id, foreground_resource_id, element_type, element_style_type \
         FROM element NOT INDEXED",
        MAX_ROWS,
        |r| {
            let is_words = integer(r.get_ref(2)?) == Some(6) && integer(r.get_ref(3)?) == Some(4);
            if let (true, Some(slide), Some(text)) =
                (is_words, integer(r.get_ref(0)?), integer(r.get_ref(1)?))
            {
                shown.entry(slide).or_default().push(text);
            }
            Ok(())
        },
    );
    let mut slides: HashMap<i64, Vec<(i64, i64)>> =
        songs.iter().map(|(_, id, _)| (*id, Vec::new())).collect();
    let slides_read = each_row(
        &db,
        "SELECT rowid, presentation_id, order_index FROM slide NOT INDEXED",
        MAX_ROWS,
        |r| {
            if let (Some(id), Some(song)) = (integer(r.get_ref(0)?), integer(r.get_ref(1)?))
                && let Some(list) = slides.get_mut(&song)
            {
                list.push((integer(r.get_ref(2)?).unwrap_or(i64::MAX), id));
            }
            Ok(())
        },
    );
    let wanted: HashSet<i64> = slides
        .values()
        .flatten()
        .filter_map(|(_, slide)| shown.get(slide))
        .flatten()
        .copied()
        .collect();
    let (texts, texts_read) = read_texts(&db, "resource_text", "resource_id", "rtf", |id| {
        wanted.contains(&id)
    });

    let none = songs.is_empty();
    let mut room = MAX_BUNDLE;
    songs.sort_by_key(|(place, id, _)| (*place, *id));
    for (_, id, song) in songs {
        let mut list = slides.remove(&id).unwrap_or_default();
        list.sort_unstable();
        let mut read = || -> Result<Vec<Part>, SkipReason> {
            let mut parts = Vec::new();
            let mut size = 0;
            for resource in list.iter().filter_map(|(_, s)| shown.get(s)).flatten() {
                let Some(t) = texts.get(resource) else {
                    continue;
                };
                let t = t.as_ref().map_err(Clone::clone)?;
                // Many slides may point at one text, so what is used is counted, not what is kept.
                size += t.len();
                room = room.checked_sub(t.len()).ok_or(SkipReason::TooLarge)?;
                if size > MAX_WORDS {
                    return Err(SkipReason::TooLarge);
                }
                parts.push(part(t)?);
            }
            Ok(parts)
        };
        let parts = read();
        add(song, parts, name, options, out);
    }
    songs_read
        .and(elements_read)
        .and(slides_read)
        .and(texts_read)?;
    if none {
        Err(SkipReason::NoWords)
    } else {
        Ok(())
    }
}

fn damaged() -> SkipReason {
    SkipReason::Unreadable("its words are damaged".into())
}

/// The song with its words, or its title and why it could not be read.
fn add(
    song: Draft,
    parts: Result<Vec<Part>, SkipReason>,
    source: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) {
    match parts {
        Ok(parts) => Draft { parts, ..song }.add(source, options, out),
        Err(reason) => out.skipped.push(Skipped {
            source: source.to_owned(),
            title: Some(song.title.trim().to_owned()).filter(|t| !t.is_empty()),
            reason,
        }),
    }
}

/// Words as EasyWorship keeps them: Rich Text, or the plain text itself. Part names stay on their
/// own lines, where the parser finds them.
fn part(bytes: &[u8]) -> Result<Part, SkipReason> {
    let words = if rtf::is_rtf(bytes) {
        rtf::words(bytes).ok_or_else(damaged)?
    } else {
        let bytes = bytes.strip_suffix(b"\0").unwrap_or(bytes);
        let s = std::str::from_utf8(bytes).map_err(|_| damaged())?;
        if s.contains('\0') {
            return Err(damaged());
        }
        s.to_owned()
    };
    // "Slide 2" only says that a slide starts; it is not sung and names no part.
    let lines: Vec<&str> = words
        .lines()
        .map(|l| if is_slide_name(l) { "" } else { l })
        .collect();
    Ok(Part {
        label: None,
        words: lines.join("\n"),
    })
}

fn is_slide_name(line: &str) -> bool {
    let line = line.trim().trim_end_matches(':');
    line.get(..5)
        .is_some_and(|w| w.eq_ignore_ascii_case("slide"))
        && line.get(5..).is_some_and(|n| {
            let n = n.trim();
            (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())
        })
}

/// A column for a `SELECT`: nothing when this version of the program does not have it, or when it
/// is absurdly long.
fn field(db: &Connection, table: &str, column: &str) -> String {
    if has_columns(db, table, &[column]) {
        format!("CASE WHEN octet_length({column}) <= {MAX_FIELD} THEN {column} END")
    } else {
        "NULL".into()
    }
}

/// Title, author, copyright and administrator, selected in that order after the row's id.
fn draft(r: &Row) -> rusqlite::Result<Draft> {
    Ok(Draft {
        title: text_at(r, 1)?,
        authors: split_authors(&text_at(r, 2)?),
        copyright: Some(text_at(r, 3)?),
        publisher: Some(text_at(r, 4)?),
        ..Draft::default()
    })
}

/// Calls `take` for each row. What was read before damage is reached is kept by the caller.
fn each_row(
    db: &Connection,
    sql: &str,
    most: usize,
    mut take: impl FnMut(&Row) -> rusqlite::Result<()>,
) -> Result<(), SkipReason> {
    let mut q = db
        .prepare(&format!("{sql} LIMIT {}", most + 1))
        .map_err(unreadable)?;
    let mut rows = q.query([]).map_err(unreadable)?;
    let mut n = 0;
    while let Some(r) = rows.next().map_err(unreadable)? {
        n += 1;
        if n > most {
            return Err(SkipReason::TooLarge);
        }
        take(r).map_err(unreadable)?;
    }
    Ok(())
}

type Texts = HashMap<i64, Result<Vec<u8>, SkipReason>>;

/// Rich Text by the id it belongs to, with the reason reading stopped early, if it did.
fn read_texts(
    db: &Connection,
    table: &str,
    id: &str,
    column: &str,
    wanted: impl Fn(i64) -> bool,
) -> (Texts, Result<(), SkipReason>) {
    let mut texts = Texts::new();
    let mut room = MAX_BUNDLE;
    let mut full = false;
    let sql = format!(
        "SELECT {id}, octet_length({column}) > {MAX_WORDS}, \
         CASE WHEN octet_length({column}) <= {MAX_WORDS} THEN {column} END \
         FROM {table} NOT INDEXED"
    );
    let read = each_row(db, &sql, MAX_ROWS, |r| {
        let Some(id) = integer(r.get_ref(0)?).filter(|id| wanted(*id)) else {
            return Ok(());
        };
        let text = match r.get_ref(2)? {
            _ if integer(r.get_ref(1)?) == Some(1) => Err(SkipReason::TooLarge),
            ValueRef::Text(b) | ValueRef::Blob(b) => match room.checked_sub(b.len()) {
                Some(left) => {
                    room = left;
                    Ok(b.to_vec())
                }
                None => {
                    full = true;
                    Err(SkipReason::TooLarge)
                }
            },
            _ => Ok(Vec::new()),
        };
        texts.insert(id, text);
        Ok(())
    });
    let read = if full {
        Err(SkipReason::TooLarge)
    } else {
        read
    };
    (texts, read)
}

fn integer(v: ValueRef) -> Option<i64> {
    match v {
        ValueRef::Integer(n) => Some(n),
        ValueRef::Text(b) => std::str::from_utf8(b).ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn text_at(r: &Row, column: usize) -> rusqlite::Result<String> {
    Ok(match r.get_ref(column)? {
        ValueRef::Text(b) | ValueRef::Blob(b) => match std::str::from_utf8(b) {
            Ok(s) => s.to_owned(),
            Err(_) => decode_windows(b, 1252),
        },
        ValueRef::Integer(n) => n.to_string(),
        _ => String::new(),
    })
}

/// The same field holds any text the operator typed, so only what can be a CCLI number is one.
fn ccli(s: &str) -> Option<String> {
    let s = s.trim();
    let is_number = (4..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| s.to_owned())
}
