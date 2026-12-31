//! Lyrics to groups and slides (SONG-15 – SONG-29). Local, deterministic, no I/O.
//!
//! Every input line ends up in a slide, a caption, a group name or [`Parsed::removed`]; nothing is
//! dropped silently (songs invariant 6). [`Parsed::source_text`] writes the result back as tidy
//! text that parses to the same groups, which is what a song stores.

mod assemble;
pub(crate) mod cleanup;
pub(crate) mod credits;
pub(crate) mod heading;
mod numbers;
mod parts;
#[cfg(test)]
mod tests;

use unicode_normalization::char::is_combining_mark;

pub use credits::{FoundCredits, split_authors};
pub use heading::GroupKind;
pub(crate) use numbers::{Style as NumberStyle, leading_number};
pub use parts::{name_parts, plain_from_synced};

/// Default lines per slide (SONG-22).
pub const DEFAULT_LINES_PER_SLIDE: u8 = 2;

#[derive(Clone, Debug)]
pub struct ParseOptions {
    /// 1–4; other values are clamped.
    pub lines_per_slide: u8,
    /// The song's own group names. Each is a heading when it stands alone in square brackets.
    pub extra_headings: Vec<String>,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            lines_per_slide: DEFAULT_LINES_PER_SLIDE,
            extra_headings: Vec::new(),
        }
    }
}

impl ParseOptions {
    pub fn lines(lines_per_slide: u8) -> Self {
        Self {
            lines_per_slide,
            ..Self::default()
        }
    }
}

/// Why a line (or part of one) is not on a slide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    Chords,
    RepeatMark,
    /// The "… Lyrics" line that names the song.
    TitleLine,
    WebClutter,
    NumberOnly,
    Metadata,
    /// Kept as a credit field (SONG-25).
    Credit,
    /// A remark inside a heading, such as `[Chorus: Choir]`.
    HeadingNote,
    /// Punctuation with no words.
    Ornament,
    /// A verse number typed at the start of a hymn verse.
    VerseNumber,
    /// A "Refrain" mark inside a hymn verse.
    RefrainMark,
}

/// One entry of "Show what was removed" (SONG-28).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    /// 1-based line of the pasted text.
    pub line: usize,
    pub text: String,
    pub why: Why,
}

/// SONG-27: a lyric line to mark "Looks like a heading?".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingHint {
    pub line: usize,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedSlide {
    pub lines: Vec<String>,
    pub caption: Option<String>,
    /// A blank line followed in the text, so a re-split must not join it to the next slide.
    pub ends_stanza: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedGroup {
    pub name: String,
    pub kind: GroupKind,
    pub slides: Vec<ParsedSlide>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// Every group once, in source order.
    pub groups: Vec<ParsedGroup>,
    /// Group indexes as printed, repeats included.
    pub printed: Vec<usize>,
    /// Group indexes as sung: `printed`, or with the refrain after every verse (SONG-18).
    pub order: Vec<usize>,
    pub credits: FoundCredits,
    /// A title found in the text ("… Lyrics" or `Title: …`).
    pub title: Option<String>,
    pub removed: Vec<Removed>,
    pub hints: Vec<HeadingHint>,
    /// Group names were guessed, not read (SONG-124).
    pub guessed_names: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RenameError {
    #[error("There is no such part.")]
    NoSuchGroup,
    #[error("A part needs a name of 1 to 80 characters, without brackets.")]
    BadName,
    #[error("Another part already has that name.")]
    NameTaken,
}

/// Trims a group name and checks it (SONG-32: 80 characters).
pub(crate) fn tidy_group_name(name: &str) -> Option<String> {
    let name = normalise(name);
    let ok = (1..=80).contains(&name.chars().count()) && !name.contains(['[', ']']);
    ok.then_some(name)
}

impl Parsed {
    /// How many lines "Cleaned up N lines" counts.
    pub fn cleaned_up(&self) -> usize {
        let mut lines: Vec<usize> = self.removed.iter().map(|r| r.line).collect();
        lines.sort_unstable();
        lines.dedup();
        lines.len()
    }

    pub fn slide_count(&self) -> usize {
        self.groups.iter().map(|g| g.slides.len()).sum()
    }

    /// No words at all: only headings, or nothing.
    pub fn is_empty(&self) -> bool {
        !self
            .groups
            .iter()
            .flat_map(|g| &g.slides)
            .any(|s| !s.lines.is_empty() || s.caption.is_some())
    }

    /// Changes one group's name before saving (SONG-124).
    pub fn rename_group(&mut self, index: usize, name: &str) -> Result<(), RenameError> {
        let name = tidy_group_name(name).ok_or(RenameError::BadName)?;
        let lower = name.to_lowercase();
        if self
            .groups
            .iter()
            .enumerate()
            .any(|(i, g)| i != index && g.name.to_lowercase() == lower)
        {
            return Err(RenameError::NameTaken);
        }
        let g = self.groups.get_mut(index).ok_or(RenameError::NoSuchGroup)?;
        g.kind = GroupKind::of(&name);
        g.name = name;
        Ok(())
    }

    /// Tidy text that parses to the same groups. A repeated group is a bare heading.
    pub fn source_text(&self) -> String {
        let mut out = String::new();
        let mut seen = vec![false; self.groups.len()];
        for &i in &self.printed {
            let Some(g) = self.groups.get(i) else {
                continue;
            };
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(&format!("[{}]\n", g.name));
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            for s in &g.slides {
                for l in &s.lines {
                    out.push_str(l);
                    out.push('\n');
                }
                for c in s.caption.iter().flat_map(|c| c.lines()) {
                    out.push_str(&format!("> {c}\n"));
                }
                if s.ends_stanza {
                    out.push('\n');
                }
            }
        }
        out.truncate(out.trim_end().len());
        out
    }
}

/// SONG-26 spacing: every kind of space, zero-width space and control character becomes a single
/// space. Joiners (U+200C, U+200D) stay, because some scripts need them.
pub(crate) fn normalise(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if c.is_whitespace() || c.is_control() || matches!(c, '\u{200b}' | '\u{2060}' | '\u{feff}')
        {
            gap = !out.is_empty();
        } else {
            if std::mem::take(&mut gap) {
                out.push(' ');
            }
            out.push(c);
        }
    }
    out
}

/// SONG-26: the first letter becomes a capital ("'twas" → "'Twas"). A line starting with a digit,
/// or in a script without capitals, stays as it is.
pub(crate) fn capitalise(s: &str) -> String {
    let Some((at, c)) = s
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric() && !is_combining_mark(*c))
    else {
        return s.to_owned();
    };
    let mut up = c.to_uppercase();
    // Georgian has capitals in Unicode but does not start lines with them.
    let georgian = ('\u{10d0}'..='\u{10ff}').contains(&c);
    match (up.next(), up.next()) {
        (Some(u), None) if u != c && !georgian => {
            let (head, tail) = s.split_at(at);
            let tail = tail.get(c.len_utf8()..).unwrap_or_default();
            format!("{head}{u}{tail}")
        }
        _ => s.to_owned(),
    }
}

/// Splits on every line-break convention, including CRLF and the Unicode separators.
pub(crate) fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    let is_break = |c| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let s = rest?;
        let Some(at) = s.find(is_break) else {
            rest = None;
            return Some(s);
        };
        let (line, tail) = s.split_at(at);
        rest = tail.strip_prefix("\r\n").or_else(|| {
            let mut c = tail.chars();
            c.next();
            Some(c.as_str())
        });
        Some(line)
    })
}

/// One thing inside a stanza.
#[derive(Clone, Debug)]
enum Item {
    /// A lyric line and its 1-based number in the pasted text.
    Line(String, usize),
    Caption(String),
}

/// A heading and what is printed under it, before repeats are folded together.
#[derive(Clone, Debug)]
struct Section {
    name: String,
    kind: GroupKind,
    stanzas: Vec<Vec<Item>>,
}

struct Reader<'a> {
    options: &'a ParseOptions,
    sections: Vec<Section>,
    in_stanza: bool,
    out: Parsed,
}

/// Parses pasted or imported lyrics.
pub fn parse(text: &str, options: &ParseOptions) -> Parsed {
    let lines: Vec<String> = split_lines(text).map(normalise).collect();
    let numbered = numbers::numbered_verses(&lines, options);
    let unlabelled = author_lines(&lines);
    let mut r = Reader {
        options,
        sections: Vec::new(),
        in_stanza: false,
        out: Parsed::default(),
    };
    for (i, line) in lines.iter().enumerate() {
        if line.is_empty() {
            r.in_stanza = false;
        } else if let Some((n, rest)) = numbered.get(&i) {
            r.open(format!("Verse {n}"), GroupKind::Verse);
            r.line(i + 1, rest);
        } else if unlabelled.contains(&i) {
            let names = split_authors(line);
            r.out.credits.add(credits::CreditLine::Authors(names));
            r.remove(i + 1, line, Why::Credit);
        } else {
            r.line(i + 1, line);
        }
    }
    r.peel_embed();
    let (sections, mut out) = (r.sections, r.out);
    assemble::assemble(sections, options, &mut out);
    out
}

/// SongSelect prints the writers without a label, next to the CCLI or © line: "Ada Obi | F. Cole".
fn author_lines(lines: &[String]) -> std::collections::HashSet<usize> {
    let solid: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.is_empty())
        .map(|(i, l)| (i, l.as_str()))
        .collect();
    let credit: Vec<bool> = solid
        .iter()
        .map(|(_, l)| credits::credit_line(l).is_some())
        .collect();
    let is_credit = |k: Option<usize>| k.and_then(|k| credit.get(k)).copied().unwrap_or(false);
    solid
        .iter()
        .enumerate()
        .filter(|&(k, &(_, l))| {
            let (before, after) = (is_credit(k.checked_sub(1)), is_credit(Some(k + 1)));
            !is_credit(Some(k))
                && ((before && after) || ((before || after) && l.contains(" | ")))
                && credits::is_name_like(l)
                && l.contains(' ')
                && !l.starts_with(['>', '[', '('])
                && heading::heading(l, &[]).is_none()
        })
        .map(|(_, &(i, _))| i)
        .collect()
}

impl Reader<'_> {
    fn remove(&mut self, line: usize, text: &str, why: Why) {
        self.out.removed.push(Removed {
            line,
            text: text.to_owned(),
            why,
        });
    }

    fn open(&mut self, name: String, kind: GroupKind) {
        self.sections.push(Section {
            name,
            kind,
            stanzas: Vec::new(),
        });
        self.in_stanza = false;
    }

    fn push(&mut self, item: Item) {
        if self.sections.is_empty() {
            self.open("Lyrics".into(), GroupKind::Lyrics);
        }
        if let Some(s) = self.sections.last_mut() {
            if !self.in_stanza {
                s.stanzas.push(Vec::new());
                self.in_stanza = true;
            }
            if let Some(st) = s.stanzas.last_mut() {
                st.push(item);
            }
        }
    }

    /// Lyric sites end the last sung line with "Embed". Looked for once everything else is out of
    /// the way, so that clutter below it does not hide it.
    fn peel_embed(&mut self) {
        while let Some(stanza) = self.sections.last_mut().and_then(|s| s.stanzas.last_mut())
            && let Some(Item::Line(text, no)) = stanza.last()
            && let Some((head, mark)) = cleanup::split_embed(text)
        {
            let (head, mark, no) = (head.to_owned(), mark.to_owned(), *no);
            stanza.pop();
            self.in_stanza = !stanza.is_empty();
            if !self.in_stanza
                && let Some(s) = self.sections.last_mut()
            {
                s.stanzas.pop();
            }
            self.remove(no, &mark, Why::WebClutter);
            self.line(no, &head);
        }
    }

    /// Reads one non-blank line, peeling marks and labels off it until lyrics (or nothing) remain.
    fn line(&mut self, no: usize, line: &str) {
        let mut rest = line.trim().to_owned();
        while !rest.is_empty() {
            if let Some(c) = rest.strip_prefix('>') {
                match c.trim() {
                    "" => self.remove(no, &rest, Why::Ornament),
                    c => self.push(Item::Caption(c.to_owned())),
                }
                return;
            }
            let text = capitalise(&rest);
            if cleanup::is_repeat_mark(&text, false) {
                return self.remove(no, &rest, Why::RepeatMark);
            }
            if let Some((head, mark)) = cleanup::split_trailing_repeat(&rest) {
                self.remove(no, mark, Why::RepeatMark);
                rest = head.to_owned();
                continue;
            }
            if let Some((mark, tail)) = cleanup::split_suggestion(&rest) {
                self.remove(no, mark, Why::WebClutter);
                rest = tail.to_owned();
                continue;
            }
            let first = self.sections.is_empty();
            if first && let Some(t) = cleanup::title_from_lyrics_line(&rest) {
                self.out.title = self.out.title.take().or(Some(t));
                return self.remove(no, &rest, Why::TitleLine);
            }
            if cleanup::is_clutter(&text) {
                return self.remove(no, &rest, Why::WebClutter);
            }
            if let Some(h) = heading::heading(&text, &self.options.extra_headings) {
                if let Some(note) = h.note {
                    let why = if cleanup::is_repeat_mark(&note, true) {
                        Why::RepeatMark
                    } else {
                        Why::HeadingNote
                    };
                    self.remove(no, &note, why);
                }
                if h.label.kind == GroupKind::Title && self.out.title.is_none() {
                    self.out.title.clone_from(&h.rest);
                }
                self.open(h.label.name, h.label.kind);
                rest = h.rest.unwrap_or_default();
                continue;
            }
            if let Some(why) = self.unsung(&text) {
                return self.remove(no, &rest, why);
            }
            if heading::looks_like_heading(&text) {
                self.out.hints.push(HeadingHint {
                    line: no,
                    text: text.clone(),
                });
            }
            return self.push(Item::Line(text, no));
        }
    }

    fn unsung(&mut self, text: &str) -> Option<Why> {
        if cleanup::is_metadata(text) {
            return Some(Why::Metadata);
        }
        if let Some(c) = credits::credit_line(text) {
            self.out.credits.add(c);
            return Some(Why::Credit);
        }
        if cleanup::is_number_only(text) {
            return Some(Why::NumberOnly);
        }
        if cleanup::is_chord_line(text) {
            return Some(Why::Chords);
        }
        cleanup::is_ornament(text).then_some(Why::Ornament)
    }
}
