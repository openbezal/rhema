//! OpenLyrics XML (SONG-107). The words go through the same parser as pasted text, so cleanup and
//! limits are the same.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use roxmltree::{Document, Node, NodeId, ParsingOptions};

use super::{IncomingSong, Note, ReadOptions, SkipReason};
use crate::model::{HymnNumber, Rights, Song};
use crate::parse::heading::label;
use crate::parse::{ParseOptions, Removed, Why, normalise, parse};

/// Elements and text runs in one song. A long hymn has a few hundred.
const MAX_NODES: u32 = 100_000;
/// `<` nested deeper than this is not a song, and is refused before parsing.
const MAX_DEPTH: usize = 64;

/// Counts open elements without building anything, so that nesting cannot exhaust the stack.
pub(super) fn too_deep(xml: &str) -> bool {
    let bytes = xml.as_bytes();
    let mut depth = 0_usize;
    for at in memchr::memchr_iter(b'<', bytes) {
        match bytes.get(at + 1) {
            Some(b'/') => depth = depth.saturating_sub(1),
            Some(b'!' | b'?') | None => {}
            Some(_) => {
                let end = memchr::memchr(b'>', bytes.get(at..).unwrap_or_default());
                let closed = end.is_some_and(|e| bytes.get(at + e - 1) == Some(&b'/'));
                depth += usize::from(!closed);
            }
        }
        if depth > MAX_DEPTH {
            return true;
        }
    }
    false
}

fn is(n: &Node<'_, '_>, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, name))
}

/// Tidy text of every `item` in `list` under `properties`.
fn texts(properties: Option<Node<'_, '_>>, list: &str, item: &str) -> Vec<String> {
    properties
        .and_then(|p| child(p, list))
        .into_iter()
        .flat_map(|l| l.children())
        .filter(|c| is(c, item))
        .map(|c| normalise(c.text().unwrap_or_default()))
        .filter(|t| !t.is_empty())
        .collect()
}

fn text_of(properties: Option<Node<'_, '_>>, name: &str) -> Option<String> {
    let t = normalise(properties.and_then(|p| child(p, name))?.text()?);
    (!t.is_empty()).then_some(t)
}

/// "v1" → "Verse 1", "c" → "Chorus", "v1a" → "Verse 1a". Other names are kept.
fn part_name(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let mut c = lower.chars();
    let word = match c.next() {
        Some('v') => "Verse",
        Some('c') => "Chorus",
        Some('p') => "Pre-Chorus",
        Some('b') => "Bridge",
        Some('e') => "Ending",
        Some('i') => "Intro",
        Some('o') => "Other",
        _ => "",
    };
    let tail = c.as_str();
    let short = !word.is_empty()
        && tail.trim_start_matches(|c: char| c.is_ascii_digit()).len() <= 1
        && tail.bytes().all(|b| b.is_ascii_alphanumeric());
    if short {
        return format!("{word} {tail}").trim_end().to_owned();
    }
    match label(name) {
        Some(l) => l.name,
        None => {
            let n: String = normalise(name)
                .chars()
                .filter(|c| !matches!(c, '[' | ']'))
                .take(80)
                .collect();
            if n.is_empty() { "Lyrics".into() } else { n }
        }
    }
}

/// The words of one `<lines>`: `<br/>` breaks a line, chords and comments are taken out and listed.
fn words(lines: Node<'_, '_>, removed: &mut Vec<Removed>) -> String {
    let mut out = String::new();
    let mut hidden: HashSet<NodeId> = HashSet::new();
    let mut drop = |text: String, why| {
        if !text.is_empty() {
            removed.push(Removed { line: 0, text, why });
        }
    };
    for n in lines.descendants() {
        if n.parent().is_some_and(|p| hidden.contains(&p.id())) {
            hidden.insert(n.id());
            if n.is_text() {
                drop(normalise(n.text().unwrap_or_default()), Why::HeadingNote);
            }
            continue;
        }
        if n.is_text() {
            // A line break in the file itself is only layout.
            out.push_str(&n.text().unwrap_or_default().replace(['\n', '\r'], " "));
        } else if is(&n, "br") {
            out.push('\n');
        } else if is(&n, "chord") {
            let name = n.attribute("name").or_else(|| n.attribute("root"));
            drop(normalise(name.unwrap_or_default()), Why::Chords);
        } else if is(&n, "comment") {
            hidden.insert(n.id());
        }
    }
    out
}

pub(super) fn read(
    xml: &str,
    name: &str,
    options: &ReadOptions,
) -> Result<IncomingSong, SkipReason> {
    if too_deep(xml) {
        return Err(SkipReason::Unreadable("it is nested too deeply".into()));
    }
    // DTDs stay refused: no entity can be declared, inside or outside the file.
    let xml_options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(xml, xml_options)
        .map_err(|e| SkipReason::Unreadable(e.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "song" {
        return Err(SkipReason::UnknownFormat);
    }
    let properties = child(root, "properties");
    let mut titles = texts(properties, "titles", "title").into_iter();
    let title = titles.next().unwrap_or_else(|| super::text::stem(name));

    let mut removed = Vec::new();
    let mut text = String::new();
    let mut names: Vec<String> = Vec::new();
    // OpenLyrics name → our name, for verseOrder. The first language wins.
    let mut by_code: HashMap<String, String> = HashMap::new();
    for verse in child(root, "lyrics")
        .into_iter()
        .flat_map(|l| l.children())
        .filter(|c| is(c, "verse"))
    {
        let code = verse.attribute("name").unwrap_or_default();
        let mut part = part_name(code);
        match by_code.entry(code.to_lowercase()) {
            Entry::Vacant(e) => {
                e.insert(part.clone());
            }
            Entry::Occupied(_) => {
                if let Some(lang) = verse.attribute("lang") {
                    let lang = lang.chars().filter(|c| c.is_alphanumeric());
                    part = format!("{part} ({})", lang.take(8).collect::<String>());
                }
            }
        }
        text.push_str(&format!("[{part}]\n"));
        names.push(part);
        for l in verse.children().filter(|c| is(c, "lines")) {
            text.push_str(&words(l, &mut removed));
            text.push_str("\n\n");
        }
    }
    let parsed = parse(
        &text,
        &ParseOptions {
            lines_per_slide: options.lines_per_slide,
            extra_headings: names,
        },
    );
    if parsed.is_empty() {
        return Err(SkipReason::NoWords);
    }
    let mut song = Song::new(&title, &parsed);
    song.aliases = titles.collect();
    song.topics = texts(properties, "themes", "theme");
    let c = &mut song.credits;
    let mut authors = texts(properties, "authors", "author");
    let mut seen = HashSet::new();
    authors.retain(|a| seen.insert(a.clone()));
    if !authors.is_empty() {
        c.authors = authors;
    }
    if let Some(t) = text_of(properties, "copyright") {
        match Rights::read(&t) {
            Some(r) => c.rights = r,
            None => c.copyright = Some(t.trim_start_matches(['\u{a9}', ' ']).to_owned()),
        }
    }
    c.ccli_number = text_of(properties, "ccliNo").or(c.ccli_number.take());
    c.publisher = text_of(properties, "publisher").or(c.publisher.take());
    c.hymn = properties
        .and_then(|p| child(p, "songbooks"))
        .into_iter()
        .flat_map(|s| s.children())
        .filter(|b| is(b, "songbook"))
        .find_map(|b| {
            let number = normalise(b.attribute("entry")?);
            let book = normalise(b.attribute("name").unwrap_or_default());
            (!number.is_empty()).then(|| HymnNumber {
                book: (!book.is_empty()).then_some(book),
                number,
            })
        });
    if c.rights == Rights::NotPermitted && !options.include_not_permitted {
        return Err(SkipReason::NotPermitted);
    }
    let mut notes = Vec::new();
    if let Some(order) = text_of(properties, "verseOrder") {
        let ids: Option<Vec<_>> = order
            .split_whitespace()
            .map(|code| {
                let name = by_code.get(&code.to_lowercase())?.to_lowercase();
                let found = song.groups().iter().find(|g| g.name.to_lowercase() == name);
                found.map(|g| g.id)
            })
            .collect();
        let a = song.default_arrangement();
        match ids {
            Some(ids) if !ids.is_empty() => song.set_order(a, &ids)?,
            _ => notes.push(Note::OrderIgnored),
        }
    }
    song.check()?;
    removed.extend(parsed.removed);
    Ok(IncomingSong {
        song,
        source: name.to_owned(),
        removed,
        notes,
    })
}
