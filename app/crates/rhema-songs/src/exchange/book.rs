//! What every hymn-book format shares: parts in, one numbered song out, likely losses flagged
//! (SONG-127 – SONG-131).

use std::collections::HashSet;

use super::{Incoming, IncomingSong, LONG_PART_LINES, Note, ReadOptions, SkipReason, Skipped};
use crate::model::{HymnNumber, Rights, Song};
use crate::parse::heading::{GroupKind, heading, label};
use crate::parse::{NumberStyle, ParseOptions, Removed, Why, leading_number, normalise, parse};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PartName {
    /// The number printed on the verse, if there was one.
    Verse(Option<u32>),
    Other(String),
}

#[derive(Clone, Debug)]
pub(super) struct Part {
    pub name: PartName,
    /// An empty line is a slide break.
    pub lines: Vec<String>,
}

/// How the default arrangement is made.
#[derive(Clone, Debug, Default)]
pub(super) enum Order {
    /// The refrain, printed once, is sung after every verse (SONG-18).
    #[default]
    RefrainAfterVerses,
    /// As written, repeats included.
    AsWritten,
    /// Part names in the order the file gives.
    Named(Vec<String>),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Draft {
    pub source: String,
    pub number: String,
    pub title: String,
    pub authors: Vec<String>,
    pub copyright: Option<String>,
    /// The printed book the words come from.
    pub publisher: Option<String>,
    pub ccli_number: Option<String>,
    pub topics: Vec<String>,
    pub rights: Rights,
    pub parts: Vec<Part>,
    pub order: Order,
    pub notes: Vec<Note>,
    pub removed: Vec<Removed>,
}

/// "007" → "7", "12 A" → "12a". `None` when it is not a hymn number.
pub(super) fn tidy_number(s: &str) -> Option<String> {
    let s: String = s.split_whitespace().collect::<String>().to_lowercase();
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let (n, tail) = s.split_at(digits);
    let n: u32 = n.parse().ok()?;
    (tail.len() <= 2 && tail.bytes().all(|b| b.is_ascii_lowercase())).then(|| format!("{n}{tail}"))
}

fn is_refrain(name: &str) -> bool {
    matches!(GroupKind::of(name), GroupKind::Refrain | GroupKind::Chorus)
}

impl Draft {
    fn note(&mut self, n: Note) {
        if !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }

    fn drop_text(&mut self, text: &str, why: Why) {
        self.removed.push(Removed {
            line: 0,
            text: text.to_owned(),
            why,
        });
    }

    /// Gives every verse its number: the printed one, else its place. A number used twice keeps
    /// both verses, the second under the next free number.
    fn number_verses(&mut self) -> Vec<(String, Option<u32>, Vec<String>)> {
        let mut printed: HashSet<u32> = HashSet::new();
        let mut place = 0;
        for p in &self.parts {
            if let PartName::Verse(n) = p.name {
                place += 1;
                printed.insert(n.unwrap_or(place));
            }
        }
        let mut used = HashSet::new();
        let (mut place, mut last) = (0, 0);
        let mut out = Vec::with_capacity(self.parts.len());
        for p in std::mem::take(&mut self.parts) {
            let n = match p.name {
                PartName::Other(name) => {
                    out.push((name, None, p.lines));
                    continue;
                }
                PartName::Verse(n) => n,
            };
            place += 1;
            let mut n = n.unwrap_or(place);
            if !used.insert(n) {
                let number = n;
                while printed.contains(&n) || used.contains(&n) {
                    n += 1;
                }
                used.insert(n);
                self.note(Note::VerseNumberTwice { number, renamed: n });
            }
            if n > last + 1 && !(1..n).all(|k| used.contains(&k)) {
                self.note(Note::VerseNumbersSkip {
                    after: last,
                    next: n,
                });
            }
            last = last.max(n);
            out.push((format!("Verse {n}"), Some(n), p.lines));
        }
        out
    }

    /// Takes a typed verse number off the start of a verse, and refrain marks out of its lines.
    fn clean_verse(&mut self, name: &str, n: u32, lines: &mut Vec<String>, typed: &mut bool) {
        if let Some(at) = lines.iter().position(|l| !l.is_empty())
            && let Some(line) = lines.get_mut(at)
            && let Some((found, style, rest)) = leading_number(line)
            && (style != NumberStyle::Spaced || found == n || *typed)
        {
            *typed = true;
            let mark = line
                .get(..line.len() - rest.len())
                .unwrap_or_default()
                .trim()
                .to_owned();
            *line = rest.to_owned();
            self.drop_text(&mark, Why::VerseNumber);
            if found != n {
                self.note(Note::VerseNumbersSkip {
                    after: n.saturating_sub(1),
                    next: found,
                });
            }
        }
        let mut marks = Vec::new();
        lines.retain(|l| {
            let is_mark =
                heading(l, &[]).is_some_and(|h| h.rest.is_none() && is_refrain(&h.label.name));
            if is_mark {
                marks.push(l.clone());
            }
            !is_mark
        });
        if !marks.is_empty() {
            self.note(Note::RefrainMark(name.to_owned()));
            marks
                .iter()
                .for_each(|m| self.drop_text(m, Why::RefrainMark));
        }
    }

    pub fn build(mut self, options: &ReadOptions) -> Result<IncomingSong, SkipReason> {
        for p in &mut self.parts {
            for l in &mut p.lines {
                *l = normalise(l);
            }
        }
        let mut parts = self.number_verses();
        let mut typed = false;
        for (name, n, lines) in &mut parts {
            if let Some(n) = n {
                self.clean_verse(name, *n, lines, &mut typed);
            }
        }
        let has_words = |l: &[String]| l.iter().any(|l| !l.is_empty());
        let sung: HashSet<String> = parts
            .iter()
            .filter(|(_, _, l)| has_words(l))
            .map(|(n, ..)| n.to_lowercase())
            .collect();
        parts.retain(|(name, _, lines)| {
            let keep = has_words(lines);
            // A bare "Refrain" after a later verse only repeats the one with words.
            if !keep && !sung.contains(&name.to_lowercase()) {
                self.note(Note::EmptyPart(name.clone()));
            }
            keep
        });
        if parts.is_empty() {
            return Err(SkipReason::NoWords);
        }
        if matches!(self.order, Order::RefrainAfterVerses) {
            let refrains: Vec<usize> = (0..parts.len())
                .filter(|&i| parts.get(i).is_some_and(|p| is_refrain(&p.0)))
                .collect();
            if let [r] = refrains.as_slice() {
                let refrain = parts.remove(*r);
                let first = parts.iter().position(|p| p.1.is_some());
                parts.insert(first.map_or(*r, |v| v + 1), refrain);
            }
        }
        self.finish(parts, options)
    }

    fn finish(
        mut self,
        parts: Vec<(String, Option<u32>, Vec<String>)>,
        options: &ReadOptions,
    ) -> Result<IncomingSong, SkipReason> {
        let text: String = parts
            .iter()
            .map(|(name, _, lines)| format!("[{name}]\n{}\n\n", lines.join("\n").trim()))
            .collect();
        let parsed = parse(
            &text,
            &ParseOptions {
                lines_per_slide: options.lines_per_slide,
                extra_headings: parts.into_iter().map(|p| p.0).collect(),
            },
        );
        if parsed.is_empty() {
            return Err(SkipReason::NoWords);
        }
        let mut song = Song::new(&self.title, &parsed);
        let a = song.default_arrangement();
        let ids: Vec<_> = song
            .groups()
            .iter()
            .map(|g| (g.name.to_lowercase(), g.id, !g.slides.is_empty()))
            .collect();
        match std::mem::take(&mut self.order) {
            Order::RefrainAfterVerses => {}
            Order::AsWritten => {
                let order: Vec<_> = parsed
                    .printed
                    .iter()
                    .filter_map(|&i| ids.get(i).map(|g| g.1))
                    .collect();
                song.set_order(a, &order)?;
            }
            Order::Named(names) => {
                let order: Option<Vec<_>> = names
                    .iter()
                    .map(|n| {
                        let n = label(n).map_or_else(|| n.trim().to_owned(), |l| l.name);
                        let n = n.to_lowercase();
                        ids.iter().find(|g| g.0 == n).map(|g| g.1)
                    })
                    .collect();
                match order {
                    // An order that leaves words out would hide a verse.
                    Some(o) if !o.is_empty() && ids.iter().all(|g| !g.2 || o.contains(&g.1)) => {
                        song.set_order(a, &o)?;
                    }
                    _ => self.note(Note::OrderIgnored),
                }
            }
        }
        for g in &parsed.groups {
            let lines = g.slides.iter().map(|s| s.lines.len()).sum();
            if lines > LONG_PART_LINES {
                self.note(Note::LongPart {
                    name: g.name.clone(),
                    lines,
                });
            }
        }
        let c = &mut song.credits;
        if !self.authors.is_empty() {
            c.authors = self.authors;
        }
        c.copyright = self.copyright.or(c.copyright.take());
        c.publisher = self.publisher.or(c.publisher.take());
        c.ccli_number = self.ccli_number.or(c.ccli_number.take());
        if self.rights != Rights::Unknown {
            c.rights = self.rights;
        }
        c.hymn = Some(HymnNumber {
            book: options.book.as_ref().map(|b| b.code.clone()),
            number: self.number,
        });
        song.topics = self.topics;
        song.check()?;
        song.import_mark = Some(song.content_mark());
        self.removed.extend(parsed.removed);
        Ok(IncomingSong {
            song,
            source: self.source,
            removed: self.removed,
            notes: self.notes,
        })
    }
}

/// Gathers the hymns of one book from any number of files.
pub(super) struct Collector<'a> {
    options: &'a ReadOptions,
    songs: Vec<IncomingSong>,
    skipped: Vec<Skipped>,
    numbers: HashSet<String>,
}

impl<'a> Collector<'a> {
    pub fn new(options: &'a ReadOptions) -> Self {
        Self {
            options,
            songs: Vec::new(),
            skipped: Vec::new(),
            numbers: HashSet::new(),
        }
    }

    pub fn skip(&mut self, source: &str, title: Option<String>, reason: SkipReason) {
        self.skipped.push(Skipped {
            source: source.to_owned(),
            title,
            reason,
        });
    }

    pub fn add(&mut self, mut draft: Draft) {
        let source = draft.source.clone();
        let raw = std::mem::take(&mut draft.number);
        let title = normalise(&draft.title);
        let Some(number) = tidy_number(&raw) else {
            return self.skip(&source, Some(title), SkipReason::NoNumber);
        };
        let shown = Some(format!("{number} {title}").trim_end().to_owned());
        if !self.numbers.insert(number.clone()) {
            return self.skip(&source, shown, SkipReason::SameNumber(number));
        }
        if draft.rights == Rights::NotPermitted && !self.options.include_not_permitted {
            return self.skip(&source, shown, SkipReason::NotPermitted);
        }
        draft.title = if title.is_empty() {
            format!("Hymn {number}")
        } else {
            title
        };
        draft.number = number;
        match draft.build(self.options) {
            Ok(s) => self.songs.push(s),
            Err(reason) => self.skip(&source, shown, reason),
        }
    }

    pub fn finish(mut self, out: &mut Incoming) {
        if self.numbers.is_empty() && self.skipped.is_empty() {
            return;
        }
        let value = |n: &str| -> u32 {
            let digits = n.trim_end_matches(|c: char| !c.is_ascii_digit());
            digits.parse().unwrap_or(0)
        };
        self.songs.sort_by_key(|s| {
            let n = s.song.credits.hymn.as_ref().map_or("", |h| &h.number);
            (value(n), n.to_owned())
        });
        let mut all: Vec<u32> = self.numbers.iter().map(|n| value(n)).collect();
        all.sort_unstable();
        for w in all.windows(2) {
            if let [a, b] = w
                && b - a > 1
            {
                out.missing_numbers.push((a + 1, b - 1));
            }
        }
        out.book.clone_from(&self.options.book);
        out.songs.append(&mut self.songs);
        out.skipped.append(&mut self.skipped);
    }
}
