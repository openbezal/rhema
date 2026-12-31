//! Hymn books as a folder of text files, one hymn each (SONG-128, SONG-129).

use super::book::{Collector, Draft, Order, Part, PartName, tidy_number};
use super::text::stem;
use super::{Format, Note, SkipReason};
use crate::model::Rights;
use crate::parse::heading::{GroupKind, heading};
use crate::parse::{
    NumberStyle, Removed, Why, leading_number, normalise, split_authors, split_lines,
};

fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

/// `001 – Title` → ("001", "Title").
fn numbered_title(line: &str) -> Option<(&str, &str)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (n, rest) = line.split_at(digits);
    let title = rest.trim_start().strip_prefix(is_dash)?.trim();
    ((1..=4).contains(&digits) && !title.is_empty()).then_some((n, title))
}

fn header<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = line.split_once(':')?;
    k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
}

/// Which text format this is, judged by its first lines.
pub(super) fn recognise(text: &str) -> Format {
    let mut lines = split_lines(text)
        .map(normalise)
        .skip_while(String::is_empty)
        .take(12);
    let Some(first) = lines.next() else {
        return Format::PlainText;
    };
    if header(&first, "Title").is_some() && lines.any(|l| header(&l, "Hymnal").is_some()) {
        return Format::LabelledHymn;
    }
    let second_blank = split_lines(text)
        .map(normalise)
        .skip_while(String::is_empty)
        .nth(1)
        .is_some_and(|l| l.is_empty());
    if numbered_title(&first).is_some() && second_blank {
        Format::NumberedHymn
    } else {
        Format::PlainText
    }
}

/// Blocks headed by a verse number or a label. A block without a head goes on with the part above
/// it, after a slide break.
fn parts(lines: &[String]) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut block_start = true;
    for line in lines {
        if line.is_empty() {
            if let Some(p) = out.last_mut() {
                p.lines.push(String::new());
            }
            block_start = true;
            continue;
        }
        let number = match leading_number(line) {
            Some((n, NumberStyle::Alone, _)) if block_start => Some(PartName::Verse(Some(n))),
            _ => None,
        };
        let labelled = || {
            let h = heading(line, &[])?;
            if h.rest.is_some() || !(block_start || line.starts_with('[')) {
                return None;
            }
            // "[Refrain]" in the middle of a verse is a mark, not a part (SONG-131).
            let refrain = matches!(h.label.kind, GroupKind::Refrain | GroupKind::Chorus);
            if refrain && !block_start {
                return None;
            }
            let digits = h.label.name.strip_prefix("Verse ");
            Some(match digits.and_then(|d| d.parse().ok()) {
                Some(n) => PartName::Verse(Some(n)),
                None if h.label.kind == GroupKind::Verse && digits.is_none() => {
                    PartName::Verse(None)
                }
                None => PartName::Other(h.label.name),
            })
        };
        if let Some(name) = number.or_else(labelled) {
            out.push(Part {
                name,
                lines: Vec::new(),
            });
        } else {
            if out.is_empty() {
                out.push(Part {
                    name: PartName::Verse(None),
                    lines: Vec::new(),
                });
            }
            if let Some(p) = out.last_mut() {
                p.lines.push(line.clone());
            }
        }
        block_start = false;
    }
    out
}

/// The digits a file name starts with: `001.txt` → "001".
fn number_in_name(name: &str) -> String {
    stem(name)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect()
}

pub(super) fn read(text: &str, format: Format, name: &str, out: &mut Collector<'_>) {
    let lines: Vec<String> = split_lines(text)
        .map(normalise)
        .skip_while(String::is_empty)
        .collect();
    let Some((first, rest)) = lines.split_first() else {
        return out.skip(name, None, SkipReason::NoWords);
    };
    let mut draft = Draft {
        source: name.to_owned(),
        number: number_in_name(name),
        ..Draft::default()
    };
    if format == Format::LabelledHymn || header(first, "Title").is_some() {
        labelled(&lines, &mut draft);
    } else {
        // Without "001 – Title" the first line is the title and the file name has the number.
        let (number, title) = numbered_title(first).unwrap_or(("", first));
        if !number.is_empty() {
            draft.number = number.to_owned();
        }
        draft.title = title.to_owned();
        draft.parts = parts(rest);
    }
    out.add(draft);
}

/// `Title:`, `Author:`, `Copyright:`, `CCLI:`, `Hymnal:`, `PlayOrder:`, a blank line, the words.
fn labelled(lines: &[String], d: &mut Draft) {
    let end = lines
        .iter()
        .position(|l| l.is_empty() || !l.contains(':') || l.starts_with('['))
        .unwrap_or(lines.len());
    let (head, body) = lines.split_at(end);
    for line in head {
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.trim();
        match key.trim().to_lowercase().as_str() {
            "title" => d.title = value.to_owned(),
            "author" => {
                let names = value.trim_start_matches(['\u{a9}', ' ']);
                d.authors = split_authors(names);
            }
            "copyright" => match Rights::read(value) {
                Some(r) => d.rights = r,
                None => d.notes.push(Note::UnknownRights(value.to_owned())),
            },
            "ccli" => {
                let digits: String = value.chars().filter(char::is_ascii_digit).collect();
                d.ccli_number = (!digits.is_empty()).then_some(digits);
            }
            "hymnal" => {
                let n = value
                    .split_whitespace()
                    .find_map(|w| tidy_number(w.trim_start_matches('#')));
                if let Some(n) = n {
                    d.number = n;
                }
            }
            "playorder" => {
                let names: Vec<String> = value
                    .split(',')
                    .map(|n| n.trim().to_owned())
                    .filter(|n| !n.is_empty())
                    .collect();
                if !names.is_empty() {
                    d.order = Order::Named(names);
                }
            }
            _ => d.removed.push(Removed {
                line: 0,
                text: line.clone(),
                why: Why::Metadata,
            }),
        }
    }
    d.parts = parts(body);
}
