//! OpenLP's song database, `songs.sqlite`.

use std::collections::{HashMap, HashSet};

use roxmltree::{Document, ParsingOptions};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Row};
use unicode_normalization::UnicodeNormalization;

use super::super::openlyrics::too_deep;
use super::super::{Incoming, Note, ReadOptions, SkipReason, Skipped};
use super::{Draft, MAX_SONGS, MAX_WORDS, Part, has_columns};
use crate::model::{HymnNumber, limits};
use crate::parse::heading::label;
use crate::parse::{Removed, Why, normalise};

/// Rows read from a table that joins songs to writers, topics or books.
const MAX_LINKS: usize = 500_000;
/// Most writers, topics or books of one song.
const MAX_EACH: usize = 100;
const MAX_NODES: u32 = 100_000;
/// Most parts one song may hold before they are looked at, and most steps in its order.
pub(super) const MAX_PARTS: usize = 2_000;

/// A part before it has a name of its own: "Verse", "1", and its words.
pub(super) struct Kept {
    pub word: String,
    pub number: String,
    pub words: String,
}

/// Gives every part a name no other part has, unless the words are the same too. More parts than a
/// song can hold (a reading, a line a slide) become one run of slides without names.
pub(super) fn name_parts(kept: Vec<Kept>) -> Vec<Part> {
    let numbered: HashSet<String> = kept
        .iter()
        .filter(|k| !matches!(k.number.as_str(), "" | "1"))
        .map(|k| k.word.clone())
        .collect();
    let base = |k: &Kept| {
        // A lone chorus is "Chorus", not "Chorus 1".
        let alone = k.number == "1" && k.word != "Verse" && !numbered.contains(&k.word);
        if k.number.is_empty() || alone {
            k.word.clone()
        } else {
            format!("{} {}", k.word, k.number)
        }
    };
    let asked: HashSet<String> = kept.iter().map(|k| base(k).to_lowercase()).collect();
    let mut taken: HashSet<String> = HashSet::new();
    let mut known: HashMap<(String, String), String> = HashMap::new();
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut parts = Vec::new();
    for k in kept {
        let words = k.words.trim().to_owned();
        if words.is_empty() {
            parts.push(Part::default());
            continue;
        }
        let first = base(&k);
        let key = (first.to_lowercase(), words.clone());
        let name = match known.get(&key) {
            Some(n) => n.clone(),
            None => {
                let mut name = first.clone();
                if !taken.insert(name.to_lowercase()) {
                    let stem = first
                        .trim_end_matches(|c: char| c.is_ascii_digit())
                        .trim_end();
                    let n = next.entry(stem.to_lowercase()).or_insert(1);
                    loop {
                        *n += 1;
                        name = format!("{stem} {n}");
                        let lower = name.to_lowercase();
                        if !asked.contains(&lower) && taken.insert(lower) {
                            break;
                        }
                    }
                }
                known.insert(key, name.clone());
                name
            }
        };
        parts.push(Part {
            label: Some(name),
            words,
        });
    }
    if taken.len() > limits::GROUPS {
        for p in &mut parts {
            p.label = None;
        }
    }
    parts
}

/// Fills in the order. `find` gives the parts one step stands for; a step that stands for none
/// makes the whole order worthless.
pub(super) fn set_order(draft: &mut Draft, steps: &[&str], find: impl Fn(&str) -> Vec<usize>) {
    if steps.is_empty() {
        return;
    }
    let mut order = Vec::new();
    let mut fits = steps.len() <= MAX_PARTS && draft.parts.iter().any(|p| p.label.is_some());
    for step in steps {
        if !fits {
            break;
        }
        let found = find(step);
        fits = !found.is_empty() && order.len() <= MAX_PARTS;
        let mut said = HashSet::new();
        for i in found {
            // A part kept twice with the same words is still sung once here.
            let name = draft.parts.get(i).and_then(|p| p.label.as_deref());
            if name.is_some_and(|n| said.insert(n)) {
                order.push(i);
            }
        }
    }
    if fits && !order.is_empty() {
        draft.order = order;
    } else {
        draft.notes.push(Note::OrderIgnored);
    }
}

fn is_chord(s: &str) -> bool {
    const MORE: &[&str] = &[
        "maj", "Maj", "min", "dim", "aug", "sus", "add", "m", "M", "\u{b0}", "\u{f8}", "\u{394}",
        "+", "-", "(", ")", "#", "b", "\u{266f}", "\u{266d}",
    ];
    // H is B in German and Scandinavian songs.
    let Some(mut rest) = s.strip_prefix(|c: char| ('A'..='H').contains(&c)) else {
        return matches!(s, "N.C." | "NC");
    };
    while !rest.is_empty() {
        let digit = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
        if let Some(bass) = rest.strip_prefix('/') {
            let note = bass.strip_prefix(|c: char| ('A'..='H').contains(&c));
            if note.is_some_and(|b| matches!(b, "" | "#" | "b" | "\u{266f}" | "\u{266d}")) {
                return true;
            }
            if !digit(bass) {
                return false;
            }
            rest = bass;
        } else if let Some(r) = MORE.iter().find_map(|p| rest.strip_prefix(p)) {
            rest = r;
        } else if let Some(r) = rest.strip_prefix(|c: char| c.is_ascii_digit()) {
            rest = r;
        } else {
            return false;
        }
    }
    true
}

/// Takes out chords in square brackets. Other brackets stay: they are headings or words.
pub(super) fn take_chords(words: &str, removed: &mut Vec<Removed>) -> String {
    let mut lines = Vec::new();
    for line in words.lines() {
        let mut pieces = line.split('[');
        let mut kept = pieces.next().unwrap_or_default().to_owned();
        let mut any = false;
        for piece in pieces {
            let chord = piece.split_once(']').filter(|(inner, _)| {
                let mut names = inner
                    .split(|c: char| c.is_whitespace() || c == '|')
                    .filter(|t| !t.is_empty())
                    .peekable();
                inner.len() <= 40 && names.peek().is_some() && names.all(is_chord)
            });
            if let Some((inner, rest)) = chord {
                any = true;
                removed.push(Removed {
                    line: 0,
                    text: normalise(inner),
                    why: Why::Chords,
                });
                kept.push_str(rest);
            } else {
                kept.push('[');
                kept.push_str(piece);
            }
        }
        // A line of chords alone must not leave a gap, which would start a slide.
        if !any {
            lines.push(kept);
        } else if !kept.trim().is_empty() {
            // A chord may stand between a letter and its accent.
            lines.push(kept.nfc().collect());
        }
    }
    lines.join("\n")
}

/// Adds the song, with the chords that were taken out of it.
pub(super) fn add(
    draft: Draft,
    removed: Vec<Removed>,
    source: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) {
    let before = out.songs.len();
    draft.add(source, options, out);
    if let Some(song) = out.songs.get_mut(before) {
        song.removed.extend(removed);
    }
}

pub fn is_songs(db: &Connection) -> bool {
    has_columns(db, "songs", &["id", "title", "lyrics"])
        && has_columns(db, "authors", &["id"])
        && has_columns(db, "authors_songs", &["author_id", "song_id"])
}

fn unreadable(e: impl std::fmt::Display) -> SkipReason {
    SkipReason::Unreadable(e.to_string())
}

/// A column as text, whatever type it was stored with. Empty for one that is missing.
fn text(row: &Row<'_>, column: &str) -> String {
    match row.get_ref(column) {
        Ok(ValueRef::Text(b) | ValueRef::Blob(b)) => String::from_utf8_lossy(b).into_owned(),
        Ok(ValueRef::Integer(n)) => n.to_string(),
        Ok(ValueRef::Real(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Song id → rows of `sql`, whose first column is the song and whose others are named.
fn linked<T>(
    db: &Connection,
    sql: &str,
    read: impl Fn(&Row<'_>) -> Option<T>,
) -> HashMap<i64, Vec<T>> {
    let mut all: HashMap<i64, Vec<T>> = HashMap::new();
    let mut fill = || -> rusqlite::Result<()> {
        let mut q = db.prepare(sql)?;
        let mut rows = q.query([])?;
        for _ in 0..MAX_LINKS {
            let Some(row) = rows.next()? else { break };
            let Ok(song) = row.get::<_, i64>(0) else {
                continue;
            };
            let list = all.entry(song).or_default();
            if list.len() < MAX_EACH {
                list.extend(read(row));
            }
        }
        Ok(())
    };
    // A damaged table costs the credits, not the songs.
    let _ = fill();
    all
}

fn names(db: &Connection, table: &str, columns: &[&str]) -> HashMap<i64, Vec<String>> {
    let have: Vec<&str> = columns
        .iter()
        .copied()
        .filter(|c| has_columns(db, table, &["id", c]))
        .collect();
    if have.is_empty() {
        return HashMap::new();
    }
    let sql = format!("SELECT id, {} FROM {table}", have.join(", "));
    linked(db, &sql, |row| {
        Some(have.iter().map(|c| text(row, c)).collect::<Vec<_>>())
    })
    .into_iter()
    .filter_map(|(id, mut rows)| Some((id, rows.pop()?)))
    .collect()
}

/// Everything about songs that is kept outside the songs table.
struct Links {
    authors: HashMap<i64, Vec<String>>,
    topics: HashMap<i64, Vec<String>>,
    hymns: HashMap<i64, Vec<HymnNumber>>,
    books: HashMap<i64, Vec<String>>,
}

fn hymn(book: Option<&Vec<String>>, entry: &str) -> Option<HymnNumber> {
    let number = normalise(entry);
    let book = book.and_then(|b| b.first()).map(|b| normalise(b));
    (!number.is_empty()).then(|| HymnNumber {
        book: book.filter(|b| !b.is_empty()),
        number,
    })
}

fn links(db: &Connection) -> Links {
    let people = names(db, "authors", &["display_name", "first_name", "last_name"]);
    let person = |id: i64| {
        let columns = people.get(&id)?;
        let shown = normalise(columns.first()?);
        Some(if shown.is_empty() {
            normalise(&columns.join(" "))
        } else {
            shown
        })
    };
    let mut authors = HashMap::new();
    if has_columns(db, "authors_songs", &["author_id", "song_id"]) {
        let typed = has_columns(db, "authors_songs", &["author_type"]);
        let kind = if typed { "author_type" } else { "''" };
        let sql = format!("SELECT song_id, author_id, {kind} AS kind FROM authors_songs");
        authors = linked(db, &sql, |row| {
            let name = person(row.get(1).ok()?)?;
            Some((text(row, "kind"), name))
        })
        .into_iter()
        .map(|(song, mut list)| {
            // Whoever wrote the words comes first, translators last.
            list.sort_by_key(|(kind, _)| match kind.to_lowercase().as_str() {
                k if k.starts_with("words") => 0,
                "translation" => 2,
                _ => 1,
            });
            (song, list.into_iter().map(|(_, name)| name).collect())
        })
        .collect();
    }
    let mut topics = HashMap::new();
    if has_columns(db, "songs_topics", &["song_id", "topic_id"]) {
        let all = names(db, "topics", &["name"]);
        topics = linked(db, "SELECT song_id, topic_id FROM songs_topics", |row| {
            all.get(&row.get(1).ok()?)?.first().cloned()
        });
    }
    let books = names(db, "song_books", &["name"]);
    let mut hymns = HashMap::new();
    if has_columns(db, "songs_songbooks", &["song_id", "songbook_id", "entry"]) {
        let sql = "SELECT song_id, songbook_id, entry FROM songs_songbooks";
        hymns = linked(db, sql, |row| {
            hymn(books.get(&row.get(1).ok()?), &text(row, "entry"))
        });
    }
    Links {
        authors,
        topics,
        hymns,
        books,
    }
}

/// `{st}` … `{/st}` around words. A brace that has no partner is something the writer typed.
fn strip_tags(words: &str) -> String {
    let is_name = |t: &str| {
        (1..=20).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let mut opened = HashSet::new();
    let mut paired = HashSet::new();
    for piece in words.split('{').skip(1) {
        let Some((tag, _)) = piece.split_once('}') else {
            continue;
        };
        match tag.strip_prefix('/') {
            Some(t) if opened.contains(t) => {
                paired.insert(t);
            }
            None if is_name(tag) => {
                opened.insert(tag);
            }
            _ => {}
        }
    }
    let mut pieces = words.split('{');
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        match piece.split_once('}') {
            // The one tag that stands alone: a line break.
            Some(("br", rest)) => {
                out.push('\n');
                out.push_str(rest);
            }
            Some((tag, rest)) if paired.contains(tag.strip_prefix('/').unwrap_or(tag)) => {
                out.push_str(rest);
            }
            _ => {
                out.push('{');
                out.push_str(piece);
            }
        }
    }
    out
}

/// One verse's words: slide splits become empty lines, formatting and chords go.
fn clean(words: &str, removed: &mut Vec<Removed>) -> String {
    let words = words.replace("[--}{--]", "\n\n").replace("[---]", "\n\n");
    take_chords(&strip_tags(&words), removed)
}

/// "v" → "Verse"; whole words are taken too.
fn word_for(kind: &str) -> String {
    match kind.trim().to_lowercase().as_str() {
        "v" | "" => "Verse".into(),
        "c" => "Chorus".into(),
        "b" => "Bridge".into(),
        "p" => "Pre-Chorus".into(),
        "i" => "Intro".into(),
        "e" => "Ending".into(),
        "o" => "Other".into(),
        k => label(k).map_or_else(|| "Other".into(), |l| l.name),
    }
}

/// The parts of a song and the codes ("v1") that its order names them by.
type Lyrics = (Vec<Kept>, Vec<String>);

fn lyrics(xml: &str, removed: &mut Vec<Removed>) -> Result<Lyrics, SkipReason> {
    let plain = |words: &str, removed: &mut Vec<Removed>| {
        let one = Kept {
            word: String::new(),
            number: String::new(),
            words: clean(words, removed),
        };
        (vec![one], vec![String::new()])
    };
    // Pasted words bring control characters that XML does not allow.
    let xml: String = xml
        .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => c,
            '\u{b}' | '\u{c}' => '\n',
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => ' ',
            c => c,
        })
        .collect();
    if !xml.starts_with('<') {
        return Ok(plain(&xml, removed));
    }
    if too_deep(&xml) {
        return Err(unreadable("it is nested too deeply"));
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(&xml, options).map_err(unreadable)?;
    let mut kept = Vec::new();
    let mut codes = Vec::new();
    for verse in doc.descendants().filter(|n| n.has_tag_name("verse")) {
        if kept.len() >= MAX_PARTS {
            return Err(SkipReason::TooLarge);
        }
        let mut words = String::new();
        for n in verse.descendants() {
            if n.is_text() {
                words.push_str(n.text().unwrap_or_default());
            } else if n.has_tag_name("br") {
                words.push('\n');
            }
        }
        let kind = verse.attribute("type").unwrap_or_default();
        let number: String = ["label", "suffix"]
            .iter()
            .filter_map(|a| verse.attribute(*a))
            .flat_map(str::chars)
            .filter(|c| c.is_alphanumeric())
            .take(10)
            .collect();
        let letter = kind.trim().chars().next().unwrap_or('v');
        codes.push(format!("{letter}{number}").to_lowercase());
        kept.push(Kept {
            word: word_for(kind),
            number: number.to_lowercase(),
            words: clean(&words, removed),
        });
    }
    Ok((kept, codes))
}

/// The parts "v1" stands for: itself, "v1a" and "v1b". A bare "c" is the first chorus.
fn parts_for(step: &str, codes: &[String]) -> Vec<usize> {
    let step = step.to_lowercase();
    let mut letters = step.chars();
    let letter = letters.next().unwrap_or_default();
    let number = letters.as_str();
    let all = |wanted: &str| -> Vec<usize> {
        let is = |code: &str| {
            code.strip_prefix(wanted).is_some_and(|rest| {
                rest.is_empty()
                    || (wanted.ends_with(|c: char| c.is_ascii_digit())
                        && rest.len() == 1
                        && rest.bytes().all(|b| b.is_ascii_alphabetic()))
            })
        };
        let found = codes.iter().enumerate().filter(|(_, c)| is(c));
        found.map(|(i, _)| i).collect()
    };
    let mut found = all(&step);
    if found.is_empty() && number.is_empty() {
        found = all(&format!("{letter}1"));
        if found.is_empty() {
            found.extend(codes.iter().position(|c| c.starts_with(letter)));
        }
    } else if found.is_empty() && number == "1" {
        found = all(&letter.to_string());
    }
    found
}

fn read_song(
    row: &Row<'_>,
    id: i64,
    links: &mut Links,
    removed: &mut Vec<Removed>,
) -> Result<Draft, (String, SkipReason)> {
    let title = text(row, "title");
    let mut draft = Draft {
        aliases: vec![text(row, "alternate_title")],
        topics: links.topics.remove(&id).unwrap_or_default(),
        authors: links.authors.remove(&id).unwrap_or_default(),
        copyright: Some(text(row, "copyright")),
        ccli_number: Some(text(row, "ccli_number")),
        ..Draft::default()
    };
    draft.hymn = links
        .hymns
        .remove(&id)
        .and_then(|h| h.into_iter().next())
        .or_else(|| {
            let book = row.get("song_book_id").ok();
            let book = book.and_then(|b: i64| links.books.get(&b));
            hymn(book, &text(row, "song_number"))
        });
    let xml = text(row, "lyrics");
    if xml.len() > MAX_WORDS {
        return Err((title, SkipReason::TooLarge));
    }
    let (kept, codes) = match lyrics(&xml, removed) {
        Ok(l) => l,
        Err(e) => return Err((title, e)),
    };
    draft.title = title;
    let unnamed = kept.iter().all(|k| k.word.is_empty());
    draft.parts = if unnamed {
        kept.into_iter()
            .map(|k| Part {
                label: None,
                words: k.words,
            })
            .collect()
    } else {
        name_parts(kept)
    };
    let order = text(row, "verse_order");
    let steps: Vec<&str> = order
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect();
    set_order(&mut draft, &steps, |step| parts_for(step, &codes));
    Ok(draft)
}

pub fn read(
    db: &Connection,
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    let ids = db
        .prepare("SELECT id FROM songs ORDER BY id LIMIT ?1")
        .and_then(|mut q| {
            q.query_map([MAX_SONGS + 1], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(unreadable)?;
    let columns: Vec<&str> = [
        "title",
        "lyrics",
        "alternate_title",
        "verse_order",
        "copyright",
        "ccli_number",
        "song_book_id",
        "song_number",
        "temporary",
    ]
    .into_iter()
    .filter(|c| has_columns(db, "songs", &[c]))
    .collect();
    let mut links = links(db);
    // One row at a time, so that a bad one costs only itself.
    let sql = format!(
        "SELECT {} FROM songs WHERE id = ?1 LIMIT 1",
        columns.join(", ")
    );
    let mut one = db.prepare(&sql).map_err(unreadable)?;
    for id in ids.iter().take(MAX_SONGS) {
        let mut removed = Vec::new();
        let song = one.query_row([id], |row| {
            // Kept only for one service; not part of the library.
            let temporary = text(row, "temporary");
            if temporary == "1" || temporary.eq_ignore_ascii_case("true") {
                return Ok(None);
            }
            Ok(Some(read_song(row, *id, &mut links, &mut removed)))
        });
        let (title, reason) = match song {
            Ok(None) => continue,
            Ok(Some(Ok(draft))) => {
                add(draft, removed, name, options, out);
                continue;
            }
            Ok(Some(Err((title, reason)))) => (Some(normalise(&title)), reason),
            Err(e) => (None, unreadable(e)),
        };
        out.skipped.push(Skipped {
            source: name.to_owned(),
            title: title.filter(|t| !t.is_empty()),
            reason,
        });
    }
    if ids.len() > MAX_SONGS {
        return Err(SkipReason::TooLarge);
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::exchange::{
        Format, IncomingSong, SourceFile, Sources, load_paths, read_files, recognise,
    };
    use crate::model::Song;
    use std::path::PathBuf;

    pub fn read_one(name: &str, bytes: &[u8]) -> Incoming {
        let files = vec![SourceFile {
            name: name.into(),
            bytes: bytes.to_vec(),
        }];
        let skipped = Vec::new();
        read_files(&Sources { files, skipped }, &ReadOptions::default()).unwrap()
    }

    pub fn order(s: &Song) -> Vec<&str> {
        let a = s.arrangement(s.default_arrangement()).unwrap();
        let name = |o: &crate::model::Occurrence| s.group(o.group).unwrap().name.as_str();
        a.items.iter().map(name).collect()
    }

    /// Lines joined by "/", slides by "|".
    pub fn words(s: &Song, group: &str) -> String {
        let g = s.groups().iter().find(|g| g.name == group).unwrap();
        let slides: Vec<_> = g.slides.iter().map(|s| s.lines.join("/")).collect();
        slides.join("|")
    }

    fn file(sql: &str) -> Vec<u8> {
        let f = tempfile::NamedTempFile::new().unwrap();
        let db = Connection::open(f.path()).unwrap();
        db.execute_batch(sql).unwrap();
        drop(db);
        std::fs::read(f.path()).unwrap()
    }

    fn song(verses: &str) -> String {
        format!(
            "<?xml version=''1.0'' encoding=''UTF-8''?>\n<song version=\"1.0\"><lyrics>{verses}</lyrics></song>"
        )
    }

    const NEW: &str = "
        CREATE TABLE authors (id INTEGER PRIMARY KEY, first_name, last_name, display_name);
        CREATE TABLE authors_songs (author_id, song_id, author_type);
        CREATE TABLE topics (id INTEGER PRIMARY KEY, name);
        CREATE TABLE songs_topics (song_id, topic_id);
        CREATE TABLE song_books (id INTEGER PRIMARY KEY, name, publisher);
        CREATE TABLE songs_songbooks (songbook_id, song_id, entry);
        CREATE TABLE songs (id INTEGER PRIMARY KEY, title, alternate_title, lyrics, verse_order,
            copyright, comments, ccli_number, theme_name, search_title, temporary BOOLEAN);";

    fn new_file() -> Vec<u8> {
        let river = song(
            "<verse type=\"v\" label=\"1\"><![CDATA[{st}The river{/st} runs {low}\nbeside the [G]road[---]and never\nstops to rest]]></verse>\
             <verse type=\"c\" label=\"1\"><![CDATA[Sing it over{br}sing it on]]></verse>\
             <verse type=\"v\" label=\"2\"><![CDATA[Ọ́dọ̀ ńṣàn\nẹ jẹ́ ká kọrin]]></verse>",
        );
        let hill = song(
            "<verse type=\"v\" label=\"1a\"><![CDATA[Up the hill]]></verse>\
             <verse type=\"v\" label=\"1b\"><![CDATA[Down the hill]]></verse>\
             <verse type=\"Bridge\" label=\"1\"><![CDATA[Hold my hand]]></verse>",
        );
        file(&format!(
            "{NEW}
            INSERT INTO authors VALUES (1,'','','Ada Obi'),(2,'Ben','Ade',''),(3,'','','Tolu Translator');
            INSERT INTO authors_songs VALUES (3,1,'translation'),(2,1,'music'),(1,1,'words'),(1,1,'music');
            INSERT INTO topics VALUES (1,'Rivers'),(2,'Ọpẹ́');
            INSERT INTO songs_topics VALUES (1,1),(1,2);
            INSERT INTO song_books VALUES (1,'Harbour Hymns','x');
            INSERT INTO songs_songbooks VALUES (1,1,'12b'),(1,2,'');
            INSERT INTO songs VALUES
              (1,'River Song','The Road','{river}','V1 c v2 C1','2020 Test Songs','','77','','',0),
              (2,'Hill Song','','{hill}','v1 b1 v9','Public Domain','','','','',NULL),
              (3,'Silent Song','','{}','','','','','','',0),
              (4,'Only Today','','{hill}','','','','','','',1),
              (5,'Broken Song','','<song><lyrics><verse>','','','','','','',0),
              (6,'Split Song','','{hill}','v1 b v1a','','','','','',0);",
            song("")
        ))
    }

    #[test]
    fn a_new_database() {
        let bytes = new_file();
        let f = SourceFile {
            name: "songs.sqlite".into(),
            bytes: bytes.clone(),
        };
        assert_eq!(recognise(&f), Some(Format::OpenLp));
        let all = read_one("songs.sqlite", &bytes);
        let titles: Vec<_> = all.songs.iter().map(|s| s.song.title.as_str()).collect();
        assert_eq!(titles, ["River Song", "Hill Song", "Split Song"]);

        let s = &all.songs[0].song;
        assert_eq!(order(s), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
        assert_eq!(
            words(s, "Verse 1"),
            "The river runs {low}/Beside the road|And never/Stops to rest"
        );
        assert_eq!(words(s, "Chorus"), "Sing it over/Sing it on");
        assert_eq!(words(s, "Verse 2"), "Ọ́dọ̀ ńṣàn/Ẹ jẹ́ ká kọrin");
        assert_eq!(s.aliases, ["The Road"]);
        assert_eq!(s.credits.authors, ["Ada Obi", "Ben Ade", "Tolu Translator"]);
        assert_eq!(s.topics, ["Rivers", "Ọpẹ́"]);
        assert_eq!(s.credits.ccli_number.as_deref(), Some("77"));
        assert_eq!(s.credits.copyright.as_deref(), Some("2020 Test Songs"));
        let hymn = s.credits.hymn.as_ref().unwrap();
        assert_eq!(
            (hymn.book.as_deref(), hymn.number.as_str()),
            (Some("Harbour Hymns"), "12b")
        );
        assert_eq!(all.songs[0].removed[0].text, "G");
        assert!(all.songs[0].notes.is_empty());

        let hill = &all.songs[1];
        assert_eq!(hill.notes, [Note::OrderIgnored]);
        assert_eq!(order(&hill.song), ["Verse 1a", "Verse 1b", "Bridge"]);
        assert_eq!(hill.song.credits.hymn, None);
        assert_eq!(
            order(&all.songs[2].song),
            ["Verse 1a", "Verse 1b", "Bridge", "Verse 1a"]
        );

        let skipped: Vec<_> = all.skipped.iter().map(|s| s.title.as_deref()).collect();
        assert_eq!(skipped, [Some("Silent Song"), Some("Broken Song")]);
        assert_eq!(all.skipped[0].reason, SkipReason::NoWords);
    }

    #[test]
    fn an_old_database() {
        let words = song("<verse type=\"v\" label=\"1\"><![CDATA[Morning on the hill]]></verse>");
        let bytes = file(&format!(
            "CREATE TABLE authors (id INTEGER PRIMARY KEY, display_name);
             CREATE TABLE authors_songs (author_id, song_id);
             CREATE TABLE song_books (id INTEGER PRIMARY KEY, name);
             CREATE TABLE songs (id INTEGER PRIMARY KEY, song_book_id, title, lyrics, song_number);
             INSERT INTO authors VALUES (1,'Ada Obi');
             INSERT INTO authors_songs VALUES (1,1),(9,1);
             INSERT INTO song_books VALUES (4,'Old Book');
             INSERT INTO songs VALUES (1,4,'Morning','{words}',31),(2,NULL,'Plain','No marks here',NULL);"
        ));
        let all = read_one("songs.sqlite", &bytes);
        assert!(all.skipped.is_empty(), "{:?}", all.skipped);
        let c = &all.songs[0].song.credits;
        assert_eq!(c.authors, ["Ada Obi"]);
        let hymn = c.hymn.as_ref().unwrap();
        assert_eq!(
            (hymn.book.as_deref(), hymn.number.as_str()),
            (Some("Old Book"), "31")
        );
        assert_eq!(all.songs[1].song.title, "Plain");
    }

    #[test]
    fn hostile_databases() {
        let deep = "<a>".repeat(50_000);
        // An end of tag inside an attribute must not hide how deep it goes.
        let hidden = "<a b=\"/>\">".repeat(49_000) + &"</a>".repeat(49_000);
        let long = "word ".repeat(MAX_WORDS / 4);
        let many = "<verse type=\"v\" label=\"1\">x</verse>".repeat(MAX_PARTS + 1);
        let bytes = file(&format!(
            "{NEW}
             INSERT INTO songs (id,title,lyrics) VALUES (1,'Deep','{deep}'),(2,'Hidden','{hidden}'),
               (3,'Long','{long}'),(4,'Many','{}'),(5,x'ff00','{}'),(6,'Bomb',
               '<!DOCTYPE a [<!ENTITY b \"c\">]><song>&b;</song>');
             INSERT INTO songs (id,title,lyrics,verse_order) VALUES (8,'Steps','{}','{}');",
            song(&many),
            song("<verse type=\"v\" label=\"1\">Still \u{b}here</verse>"),
            song("<verse type=\"c\" label=\"1\">Round again</verse>"),
            "c1 ".repeat(5_000),
        ));
        let all = read_one("songs.sqlite", &bytes);
        let skipped: Vec<_> = all
            .skipped
            .iter()
            .filter_map(|s| s.title.as_deref())
            .collect();
        assert_eq!(skipped, ["Deep", "Hidden", "Long", "Many", "Bomb"]);
        assert_eq!(all.songs.len(), 2);
        assert_eq!(all.songs[1].notes, [Note::OrderIgnored]);
        let bytes = new_file();
        for n in (0..bytes.len()).step_by(211) {
            read_one("songs.sqlite", &bytes[..n]);
        }
        for n in (100..bytes.len()).step_by(97) {
            let mut bad = bytes.clone();
            bad[n] ^= 0x5a;
            read_one("songs.sqlite", &bad);
        }
    }

    #[test]
    fn parts_get_names_of_their_own() {
        let kept = |list: &[(&str, &str, &str)]| {
            let list = list.iter().map(|(w, n, t)| Kept {
                word: (*w).into(),
                number: (*n).into(),
                words: (*t).into(),
            });
            let parts = name_parts(list.collect());
            let names = parts.into_iter().map(|p| p.label.unwrap_or_default());
            names.collect::<Vec<_>>()
        };
        let list = [
            ("Chorus", "1", "a"),
            ("Verse", "1", "b"),
            ("Verse", "1", "c"),
            ("Verse", "2", "d"),
            ("Chorus", "1", "a"),
            ("Chorus", "1", "e"),
            ("Verse", "5", " "),
        ];
        assert_eq!(
            kept(&list),
            [
                "Chorus", "Verse 1", "Verse 3", "Verse 2", "Chorus", "Chorus 2", ""
            ]
        );
        let many: Vec<_> = (0..150).map(|n| n.to_string()).collect();
        let many: Vec<_> = many.iter().map(|n| ("Verse", "1", n.as_str())).collect();
        assert!(kept(&many).iter().all(String::is_empty));
    }

    #[test]
    fn chords_go_and_other_brackets_stay() {
        for c in [
            "G",
            "F#m7",
            "Bb",
            "D/F#",
            "Csus4",
            "Gm7(b5)",
            "Hm",
            "C6/9",
            "G D",
            "N.C.",
            "E\u{266d}",
        ] {
            let mut removed = Vec::new();
            assert_eq!(
                take_chords(&format!("ri[{c}]ver"), &mut removed),
                "river",
                "{c}"
            );
            assert_eq!(removed.len(), 1);
        }
        for c in ["Chorus", "Bad", "Hey", "", "2", "Go on", "/", "Amen"] {
            let line = format!("[{c}] river [");
            assert_eq!(take_chords(&line, &mut Vec::new()), line);
        }
        let mut removed = Vec::new();
        assert_eq!(
            take_chords("[G]  [D]\na[E]\u{300} toi\n\nx", &mut removed),
            "\u{e0} toi\n\nx"
        );
        assert_eq!(strip_tags("{r}a {b}{/r} c} {/z} {"), "a {b} c} {/z} {");
    }

    /// Real files are not ours to keep here. RHEMA_SONG_SAMPLES is a folder with `videopsalm` and
    /// `openlp` folders in it, or with the files themselves. Prints no words.
    #[test]
    #[ignore = "needs RHEMA_SONG_SAMPLES"]
    fn real_files() {
        let root = PathBuf::from(std::env::var_os("RHEMA_SONG_SAMPLES").unwrap());
        let sets = [root.join("videopsalm"), root.join("openlp"), root];
        let mut read = 0;
        for f in load_paths(&sets.map(|p| p.canonicalize().unwrap_or(p))).files {
            if !matches!(recognise(&f), Some(Format::OpenLp | Format::VideoPsalm)) {
                continue;
            }
            read += 1;
            let all = read_one(&f.name, &f.bytes);
            println!("== {}: {} songs", f.name, all.songs.len());
            for s in &all.skipped {
                println!("   skipped {:?}: {}", s.title, s.reason);
            }
            for s in &all.songs {
                show(s);
            }
            if let Some(source) = super::super::videopsalm::tests::source_text(&f.bytes) {
                assert_kept(&source, &all);
            } else {
                let db = super::super::open_database(&f.bytes).unwrap();
                let mut q = db.prepare("SELECT lyrics FROM songs").unwrap();
                let lyrics = q.query_map([], |r| r.get::<_, String>(0)).unwrap();
                for xml in lyrics {
                    let doc = xml.unwrap();
                    let doc = Document::parse(doc.trim()).unwrap();
                    let text = doc.descendants().filter_map(|n| n.text());
                    assert_kept(&text.collect::<Vec<_>>().join("\n"), &all);
                }
            }
        }
        assert!(read > 0);
    }

    fn show(s: &IncomingSong) {
        let c = &s.song.credits;
        let lines = s.song.groups().iter().map(|g| {
            let n: usize = g.slides.iter().map(|s| s.lines.len()).sum();
            format!("{} ({n})", g.name)
        });
        println!(
            "   {:?} parts {:?} order {:?} by {:?} © {:?} {:?} ccli {:?} hymn {:?} topics {:?} aliases {:?} notes {:?}",
            s.song.title,
            lines.collect::<Vec<_>>(),
            order(&s.song),
            c.authors,
            c.copyright,
            c.rights,
            c.ccli_number,
            c.hymn,
            s.song.topics,
            s.song.aliases,
            s.notes
        );
    }

    /// Every word of `source` is in a song, in what was removed, or in the title of one left out.
    fn assert_kept(source: &str, all: &Incoming) {
        let split = |s: &str| -> HashSet<String> {
            let s: String = s.nfc().collect::<String>().to_lowercase();
            s.split(|c: char| !c.is_alphabetic())
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut have = HashSet::new();
        for s in &all.songs {
            have.extend(split(&s.song.title));
            have.extend(split(&s.song.lyrics));
            have.extend(split(&s.song.credits.authors.join(" ")));
            have.extend(s.removed.iter().flat_map(|r| split(&r.text)));
        }
        for s in &all.skipped {
            have.extend(split(s.title.as_deref().unwrap_or_default()));
        }
        let lost: Vec<_> = split(source)
            .into_iter()
            .filter(|w| !have.contains(w))
            .collect();
        assert!(lost.is_empty(), "lost {} words", lost.len());
    }
}
