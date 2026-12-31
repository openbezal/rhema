//! ProPresenter: `.pro4`, `.pro5` and `.pro6` (XML), 7 and later `.pro` (protocol buffers), and the
//! zips `.pro5x`, `.pro6x`, `.pro6plx`, `.probundle` and `.proplaylist`.

mod seven;
#[cfg(test)]
mod tests;
mod xml;

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use zip::ZipArchive;

use super::super::text::{decode, stem};
use super::super::{Incoming, MAX_BUNDLE, MAX_FILES, Note, ReadOptions, SkipReason, Skipped};
use super::{Draft, MAX_WORDS, Part, rtf, unreadable};
use crate::model::{SongError, limits};
use crate::parse::{normalise, split_authors, split_lines};

pub use seven::{is_seven, read as read_seven};
pub use xml::{is_xml, read as read_xml};

/// Largest single document. Pictures and videos are kept outside it.
const MAX_DOCUMENT: usize = 8 * 1024 * 1024;
/// Most a zip may unpack to.
const MAX_UNPACKED: usize = 2 * MAX_BUNDLE;
/// Most groups in one document.
const MAX_PARTS: usize = limits::EXPANDED_SLIDES;
/// Most groups in one arrangement.
const MAX_ORDER: usize = 10_000;

/// Slides under one name.
#[derive(Default)]
struct Group {
    id: String,
    name: String,
    /// The words of each slide that has any.
    slides: Vec<String>,
}

/// What every version keeps, each in its own way.
#[derive(Default)]
struct Presentation {
    /// The first one filled in is used; without any, the file name.
    titles: Vec<String>,
    /// Several names may share one text.
    writers: Vec<String>,
    /// The first one filled in is used.
    singers: Vec<String>,
    copyright: Option<String>,
    ccli_number: Option<String>,
    publisher: Option<String>,
    groups: Vec<Group>,
    /// Group ids of the arrangement in use.
    order: Vec<String>,
}

/// Ids are written with and without braces, in either case.
fn id(s: &str) -> String {
    s.trim().trim_matches(['{', '}']).to_ascii_uppercase()
}

/// The words of a slide's text boxes. A box with the words of another counts once, and the empty
/// lines used for spacing go: here they would start a new slide.
fn slide(boxes: impl IntoIterator<Item = String>) -> Option<String> {
    let mut seen = HashSet::new();
    let mut out = String::new();
    for b in boxes {
        let lines: Vec<_> = split_lines(&b)
            .map(normalise)
            .filter(|l| !l.is_empty())
            .collect();
        let words = lines.join("\n");
        if words.is_empty() || seen.contains(&words) {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&words);
        seen.insert(words);
    }
    (!out.is_empty()).then_some(out)
}

fn filled(list: Vec<String>) -> Option<String> {
    list.into_iter().find(|s| !normalise(s).is_empty())
}

/// "2019 Harbour Music"
fn copyright(year: &str, publisher: Option<&str>) -> String {
    match publisher {
        Some(p) => format!("{year} {p}"),
        None => year.to_owned(),
    }
}

impl Presentation {
    fn add(
        self,
        source: &str,
        options: &ReadOptions,
        out: &mut Incoming,
    ) -> Result<(), SkipReason> {
        let mut parts = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut size = 0;
        for g in self.groups {
            let words = g.slides.join("\n\n");
            size += words.len();
            if !g.id.is_empty() {
                at.entry(g.id).or_insert(parts.len());
            }
            parts.push(Part {
                label: Some(g.name).filter(|n| !normalise(n).is_empty()),
                words,
            });
        }
        if size > MAX_WORDS || self.order.len() > MAX_ORDER || parts.len() > MAX_PARTS {
            return Err(SkipReason::TooLarge);
        }
        // Checked before the parts are named, which is slow for very many.
        if parts.iter().any(|p| p.label.is_some()) {
            let distinct: HashSet<_> = parts
                .iter()
                .filter(|p| !p.words.is_empty())
                .map(|p| (&p.label, &p.words))
                .collect();
            if distinct.len() > limits::GROUPS {
                return Err(SkipReason::OverLimit(SongError::TooMany {
                    what: "parts",
                    actual: distinct.len(),
                    limit: limits::GROUPS,
                }));
            }
        }
        let order: Option<Vec<usize>> = self.order.iter().map(|g| at.get(g).copied()).collect();
        let notes = if order.is_some() {
            Vec::new()
        } else {
            vec![Note::OrderIgnored]
        };
        Draft {
            title: filled(self.titles).unwrap_or_else(|| stem(source)),
            authors: self.writers.iter().flat_map(|w| split_authors(w)).collect(),
            singer: filled(self.singers),
            copyright: self.copyright,
            ccli_number: self.ccli_number,
            publisher: self.publisher,
            parts,
            order: order.unwrap_or_default(),
            notes,
            ..Draft::default()
        }
        .add(source, options, out);
        Ok(())
    }
}

/// The part of a name inside a zip that is shown. It is never used as a path.
fn base(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn is_document(name: &str) -> bool {
    let file = base(name);
    // macOS adds "._River.pro" files that hold no song.
    !file.starts_with('.')
        && file.rsplit_once('.').is_some_and(|(_, ext)| {
            ["pro", "pro4", "pro5", "pro6"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

/// Whether a zip with these files holds ProPresenter documents.
pub fn is_zip(names: &[String]) -> bool {
    names.iter().any(|n| is_document(n))
}

fn read_document(
    bytes: &[u8],
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    if is_seven(bytes) {
        return read_seven(bytes, name, options, out);
    }
    let s = decode(bytes)?;
    if is_xml(&s) {
        read_xml(&s, name, options, out)
    } else {
        Err(SkipReason::UnknownFormat)
    }
}

/// Reads every document in the zip. One that can't be read is listed and the rest go on.
pub fn read_zip(
    bytes: &[u8],
    names: &[String],
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    // Opened once: `unzip` reads the whole list of files again for every one.
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(unreadable)?;
    let mut documents: Vec<&String> = names.iter().filter(|n| is_document(n)).collect();
    documents.sort();
    let mut room = MAX_UNPACKED;
    for (i, d) in documents.into_iter().enumerate() {
        let skipped = |source: &str, reason| Skipped {
            source: source.to_owned(),
            title: None,
            reason,
        };
        if i >= MAX_FILES {
            out.skipped.push(skipped(name, SkipReason::TooManyFiles));
            break;
        }
        if room == 0 {
            out.skipped.push(skipped(name, SkipReason::TooLarge));
            break;
        }
        let cap = MAX_DOCUMENT.min(room);
        let mut inside = Vec::new();
        let read = zip.by_name(d).map_err(unreadable).and_then(|f| {
            f.take(cap as u64 + 1)
                .read_to_end(&mut inside)
                .map_err(unreadable)
        });
        room = room.saturating_sub(inside.len());
        let done = match read {
            Ok(_) if inside.len() > cap => Err(SkipReason::TooLarge),
            Ok(_) => read_document(&inside, base(d), options, out),
            Err(e) => Err(e),
        };
        if let Err(reason) = done {
            out.skipped.push(skipped(base(d), reason));
        }
    }
    Ok(())
}
