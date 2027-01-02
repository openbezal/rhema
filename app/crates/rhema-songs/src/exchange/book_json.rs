//! Hymn books in one JSON file: a map of numbered hymns and a list (SONG-128). Entries
//! are read one by one, so one bad hymn does not lose the book.

use std::collections::HashMap;

use serde_json::Value;

use super::book::{Collector, Draft, Order, Part, PartName, tidy_number};
use super::{Note, SkipReason};
use crate::model::Rights;
use crate::parse::{Removed, Why, normalise, split_authors, split_lines};

/// Text of a string or number field.
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn lines(s: &str) -> Vec<String> {
    split_lines(s).map(str::to_owned).collect()
}

fn add_topic(to: &mut Vec<String>, topic: &str) {
    let topic = normalise(topic);
    let known = to.iter().any(|t| t.to_lowercase() == topic.to_lowercase());
    if !topic.is_empty() && !known {
        to.push(topic);
    }
}

/// `{"hymns": {"1": {number, title, titleWithHymnNumber, chorus, verses, category}},
/// "categories": {name: [numbers]}}`. `sound` is never read or fetched.
pub(super) fn read_map(v: &Value, source: &str, out: &mut Collector<'_>) {
    let Some(hymns) = v.get("hymns").and_then(Value::as_object) else {
        return out.skip(source, None, SkipReason::UnknownFormat);
    };
    let mut listed: HashMap<String, Vec<&str>> = HashMap::new();
    for (name, numbers) in v
        .get("categories")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        for n in numbers.as_array().into_iter().flatten() {
            if let Some(n) = tidy_number(&text(Some(n))) {
                listed.entry(n).or_default().push(name);
            }
        }
    }
    for (key, h) in hymns {
        let mut number = text(h.get("number"));
        if number.is_empty() {
            number.clone_from(key);
        }
        let mut title = text(h.get("title"));
        if title.is_empty() {
            let full = text(h.get("titleWithHymnNumber"));
            let rest = full.strip_prefix(&number).unwrap_or(&full);
            title = rest.trim_start_matches(['.', '-', ' ']).to_owned();
        }
        let mut parts: Vec<Part> = Vec::new();
        for verse in h
            .get("verses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            parts.push(Part {
                name: PartName::Verse(None),
                lines: lines(verse.as_str().unwrap_or_default()),
            });
        }
        // `false` or empty means the hymn has no chorus.
        if let Some(c) = h.get("chorus").and_then(Value::as_str)
            && !c.trim().is_empty()
        {
            let at = parts.len().min(1);
            parts.insert(
                at,
                Part {
                    name: PartName::Other("Chorus".into()),
                    lines: lines(c),
                },
            );
        }
        let mut topics = Vec::new();
        add_topic(&mut topics, &text(h.get("category")));
        for t in tidy_number(&number)
            .and_then(|n| listed.get(&n))
            .into_iter()
            .flatten()
        {
            add_topic(&mut topics, t);
        }
        out.add(Draft {
            source: source.to_owned(),
            number,
            title,
            topics,
            parts,
            ..Draft::default()
        });
    }
}

/// The part name for a `type` in the list format.
fn part_name(kind: &str, verse: Option<u32>) -> PartName {
    match crate::parse::heading::label(kind) {
        Some(l) if l.name == "Verse" => PartName::Verse(verse),
        Some(l) => PartName::Other(l.name),
        None if kind.is_empty() => PartName::Verse(verse),
        None => PartName::Other(crate::parse::capitalise(
            &normalise(kind).replace(['[', ']'], ""),
        )),
    }
}

/// `{"hymns": [{number, title, category, author, lyrics: [{type, verse, content}]}]}` with the
/// chorus written out after each verse.
pub(super) fn read_list(v: &Value, source: &str, out: &mut Collector<'_>) {
    for h in v
        .get("hymns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut number = text(h.get("number"));
        if number.is_empty() {
            number = text(h.get("id"));
        }
        let mut topics = Vec::new();
        let category = text(h.get("category"));
        // The catch-all says nothing about the hymn.
        if !category.eq_ignore_ascii_case("hymns") {
            add_topic(&mut topics, &category);
        }
        let parts = h
            .get("lyrics")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|p| Part {
                name: part_name(
                    &text(p.get("type")),
                    text(p.get("verse"))
                        .parse()
                        .ok()
                        .filter(|n| (1..1000).contains(n)),
                ),
                lines: lines(p.get("content").and_then(Value::as_str).unwrap_or_default()),
            })
            .collect();
        out.add(Draft {
            source: source.to_owned(),
            number,
            title: text(h.get("title")),
            authors: split_authors(&text(h.get("author"))),
            topics,
            parts,
            order: Order::AsWritten,
            ..Draft::default()
        });
    }
}

/// A list of strings, each one line.
fn line_list(v: Option<&Value>) -> Vec<String> {
    let all = v.and_then(Value::as_array).into_iter().flatten();
    all.filter_map(Value::as_str).flat_map(lines).collect()
}

pub(super) fn is_array_of_hymns(v: &Value) -> bool {
    v.as_array().and_then(|a| a.first()).is_some_and(|h| {
        let list = |key| h.get(key).is_some_and(Value::is_array);
        (h.get("number").is_some() && list("lyrics")) || (h.get("id").is_some() && list("verses"))
    })
}

/// Two kinds of plain list. `[{number, title, lyrics: [{type, lines}]}]` has the refrain written
/// out after each verse; `[{id, title, author, verses, chorus, addedChorus}]` has it once.
/// Both may name the `copyright` status and the `publisher`: the printed book the words come from.
pub(super) fn read_array(v: &Value, source: &str, out: &mut Collector<'_>) {
    for h in v.as_array().into_iter().flatten() {
        let mut draft = Draft {
            source: source.to_owned(),
            title: text(h.get("title")),
            authors: split_authors(&text(h.get("author"))),
            publisher: Some(text(h.get("publisher"))).filter(|p| !p.is_empty()),
            ..Draft::default()
        };
        let rights = text(h.get("copyright"));
        match Rights::read(&rights) {
            Some(r) => draft.rights = r,
            None => draft.notes.push(Note::UnknownRights(rights)),
        }
        if let Some(lyrics) = h.get("lyrics").and_then(Value::as_array) {
            draft.number = text(h.get("number"));
            draft.order = Order::AsWritten;
            for p in lyrics {
                let lines = line_list(p.get("lines"));
                let kind = text(p.get("type"));
                if kind == "heading" {
                    // Printed above a part, not sung.
                    draft.removed.extend(lines.into_iter().map(|text| Removed {
                        line: 0,
                        text,
                        why: Why::HeadingNote,
                    }));
                    continue;
                }
                draft.parts.push(Part {
                    name: part_name(&kind, None),
                    lines,
                });
            }
        } else {
            draft.number = text(h.get("id"));
            let verses = h.get("verses").and_then(Value::as_array);
            let verses = verses.into_iter().flatten().map(|v| Part {
                name: PartName::Verse(None),
                lines: line_list(Some(v)),
            });
            draft.parts.extend(verses);
            let mut name = "Chorus";
            for key in ["chorus", "addedChorus"] {
                let lines = line_list(h.get(key));
                if !lines.is_empty() {
                    draft.parts.push(Part {
                        name: PartName::Other(name.into()),
                        lines,
                    });
                    // An added chorus beside the hymn's own is sung once, at the end.
                    name = "Tag";
                }
            }
        }
        out.add(draft);
    }
}
