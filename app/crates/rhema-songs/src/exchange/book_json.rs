//! Hymn books in one JSON file: a map of numbered hymns and a list (SONG-128). Entries
//! are read one by one, so one bad hymn does not lose the book.

use std::collections::HashMap;

use serde_json::Value;

use super::SkipReason;
use super::book::{Collector, Draft, Order, Part, PartName, tidy_number};
use crate::parse::{normalise, split_authors, split_lines};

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
