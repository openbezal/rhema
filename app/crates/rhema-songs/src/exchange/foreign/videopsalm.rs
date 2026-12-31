//! VideoPsalm songbooks: almost JSON, with names that are not quoted and line breaks inside text.
//! A compressed songbook is a zip with that file inside, often still named `.json`, and an agenda
//! (`.vpagd`) is a zip with one file for each song.

use std::collections::HashSet;
use std::io::Cursor;
use std::iter::Peekable;
use std::str::Chars;

use zip::ZipArchive;

use super::super::text::{decode, stem};
use super::super::{Incoming, MAX_BUNDLE, MAX_JSON, ReadOptions, SkipReason, Skipped};
use super::openlp::{Kept, MAX_PARTS, add, name_parts, set_order, take_chords};
use super::{Draft, MAX_SONGS, MAX_WORDS, unzip};
use crate::parse::heading::heading;
use crate::parse::{normalise, split_authors};

/// Most files looked at in one zip.
const MAX_ENTRIES: usize = 1_000;

/// `Tag` of a verse: the letter `Sequence` uses for it, and our name. The program's own list has
/// no names, so S and O are only "Other".
const TAGS: [(char, &str); 10] = [
    ('v', "Verse"),
    ('c', "Chorus"),
    ('p', "Pre-Chorus"),
    ('b', "Bridge"),
    ('t', "Tag"),
    ('e', "Ending"),
    ('o', "Other"),
    ('s', "Other"),
    ('i', "Intro"),
    ('r', "Refrain"),
];

type Read<T> = Result<T, SkipReason>;

fn cut_short() -> SkipReason {
    SkipReason::Unreadable("it ends too early".into())
}

/// Reads values one after another and passes over what is not wanted. Nothing recurses, so nesting
/// costs nothing, and every step takes at least one character.
struct Reader<'a> {
    rest: Peekable<Chars<'a>>,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            rest: text.chars().peekable(),
        }
    }

    /// The next character that is not a space.
    fn peek(&mut self) -> Read<char> {
        while self
            .rest
            .next_if(|c| c.is_whitespace() || *c == '\u{feff}')
            .is_some()
        {}
        self.rest.peek().copied().ok_or_else(cut_short)
    }

    fn next(&mut self) -> Read<char> {
        self.rest.next().ok_or_else(cut_short)
    }

    fn hex(&mut self) -> Read<u32> {
        let mut n = 0;
        for _ in 0..4 {
            match self.rest.next_if(char::is_ascii_hexdigit) {
                Some(c) => n = n * 16 + c.to_digit(16).unwrap_or_default(),
                None => {
                    self.rest.peek().ok_or_else(cut_short)?;
                    return Ok(0xfffd);
                }
            }
        }
        Ok(n)
    }

    /// Quoted text, line breaks and all. Past `MAX_WORDS` the rest is read but not kept.
    fn quoted(&mut self) -> Read<String> {
        self.next()?;
        let mut out = String::new();
        // First half of a character written as two `\u` escapes.
        let mut high: Option<u32> = None;
        loop {
            let c = match self.next()? {
                '"' => return Ok(out),
                '\\' => match self.next()? {
                    'n' | 'r' => '\n',
                    't' => '\t',
                    'b' | 'f' => ' ',
                    'u' => {
                        let n = self.hex()?;
                        if (0xd800..0xdc00).contains(&n) {
                            high = Some(n);
                            continue;
                        }
                        let n = match high.take() {
                            Some(h) if (0xdc00..0xe000).contains(&n) => {
                                0x1_0000 + ((h - 0xd800) << 10) + (n - 0xdc00)
                            }
                            _ => n,
                        };
                        char::from_u32(n).unwrap_or('\u{fffd}')
                    }
                    c => c,
                },
                c => c,
            };
            high = None;
            if out.len() <= MAX_WORDS {
                out.push(c);
            }
        }
    }

    fn skip_quoted(&mut self) -> Read<()> {
        self.next()?;
        loop {
            match self.next()? {
                '"' => return Ok(()),
                '\\' => {
                    self.next()?;
                }
                _ => {}
            }
        }
    }

    /// Passes over one value, whatever it holds.
    fn skip(&mut self) -> Read<()> {
        let mut depth = 0_usize;
        loop {
            match self.peek()? {
                '"' => self.skip_quoted()?,
                '{' | '[' => {
                    self.next()?;
                    depth += 1;
                }
                '}' | ']' if depth > 0 => {
                    self.next()?;
                    depth -= 1;
                }
                _ if depth > 0 => {
                    self.next()?;
                    continue;
                }
                _ => {
                    self.bare()?;
                }
            }
            if depth == 0 {
                return Ok(());
            }
        }
    }

    /// A number, a date, true, false or null, without quotes.
    fn bare(&mut self) -> Read<String> {
        let mut out = String::new();
        while !matches!(self.rest.peek().ok_or_else(cut_short)?, ',' | '}' | ']') {
            let c = self.next()?;
            if out.len() < 100 {
                out.push(c);
            }
        }
        out.truncate(out.trim_end().len());
        Ok(out)
    }

    /// A value as text; empty for null and for anything with values inside.
    fn text(&mut self) -> Read<String> {
        match self.peek()? {
            '"' => self.quoted(),
            '{' | '[' => self.skip().map(|()| String::new()),
            _ => self
                .bare()
                .map(|t| if t == "null" { String::new() } else { t }),
        }
    }

    /// The next name in an object that has been entered, or `None` at its end.
    fn name(&mut self) -> Read<Option<String>> {
        loop {
            match self.peek()? {
                '}' => {
                    self.next()?;
                    return Ok(None);
                }
                '{' | '[' => self.skip()?,
                ',' | ':' | ']' => {
                    self.next()?;
                }
                '"' => {
                    let name = self.quoted()?;
                    if self.peek()? == ':' {
                        self.next()?;
                        return Ok(Some(name));
                    }
                }
                _ => {
                    let mut name = String::new();
                    while !matches!(
                        self.rest.peek().ok_or_else(cut_short)?,
                        ':' | ',' | '{' | '}' | '[' | ']' | '"'
                    ) {
                        let c = self.next()?;
                        if name.len() < 100 {
                            name.push(c);
                        }
                    }
                    if self.peek()? == ':' {
                        self.next()?;
                        name.truncate(name.trim_end().len());
                        return Ok(Some(name));
                    }
                }
            }
        }
    }

    /// Enters an object or a list; anything else is passed over.
    fn enter(&mut self, open: char) -> Read<bool> {
        if self.peek()? == open {
            self.next()?;
            return Ok(true);
        }
        self.skip()?;
        Ok(false)
    }

    /// Whether a list that has been entered has another value, which is next.
    fn another(&mut self) -> Read<bool> {
        loop {
            match self.peek()? {
                ']' => {
                    self.next()?;
                    return Ok(false);
                }
                ',' | ':' => {
                    self.next()?;
                }
                // Its end is missing; the object around it ends here.
                '}' => return Ok(false),
                _ => return Ok(true),
            }
        }
    }
}

#[derive(Default)]
struct Verse {
    tag: Option<usize>,
    number: String,
    words: String,
}

#[derive(Default)]
struct Song {
    id: String,
    title: String,
    alias: String,
    /// `Author` wrote the words, `Composer` the music.
    writers: [String; 2],
    topics: String,
    copyright: String,
    ccli: String,
    sequence: String,
    /// −1: sung as it is kept, not by `sequence`.
    order_index: String,
    verses: Vec<Verse>,
    too_large: bool,
}

fn read_verse(r: &mut Reader<'_>) -> Read<Verse> {
    let mut v = Verse::default();
    if r.peek()? == '"' {
        v.words = r.quoted()?;
    } else if r.enter('{')? {
        while let Some(name) = r.name()? {
            match name.as_str() {
                "Text" => v.words = r.text()?,
                "ID" => v.number = r.text()?,
                "Tag" => v.tag = r.text()?.parse().ok(),
                _ => r.skip()?,
            }
        }
    }
    Ok(v)
}

/// A song object, which must be next.
fn read_song(r: &mut Reader<'_>) -> Read<Song> {
    let mut s = Song::default();
    let mut size = 0;
    r.enter('{')?;
    while let Some(name) = r.name()? {
        let [author, composer] = &mut s.writers;
        let field = match name.as_str() {
            "Guid" => &mut s.id,
            "Text" => &mut s.title,
            "Alias" => &mut s.alias,
            "Author" => author,
            "Composer" => composer,
            "Theme" => &mut s.topics,
            "Copyright" => &mut s.copyright,
            "CCLI" => &mut s.ccli,
            "Sequence" => &mut s.sequence,
            "VerseOrderIndex" => &mut s.order_index,
            "Verses" => {
                if r.enter('[')? {
                    while r.another()? {
                        let v = read_verse(r)?;
                        size += v.words.len();
                        if size > MAX_WORDS || s.verses.len() >= MAX_PARTS {
                            s.too_large = true;
                        } else {
                            s.verses.push(v);
                        }
                    }
                }
                continue;
            }
            _ => {
                r.skip()?;
                continue;
            }
        };
        *field = r.text()?;
        size += field.len();
        if size > MAX_WORDS {
            s.too_large = true;
            field.clear();
        }
    }
    Ok(s)
}

/// `<b>`, `<cFFFF0000>`, `<s1384>`, `<fArial Black>` and what closes them: how words look.
fn is_style(tag: &str) -> bool {
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(t) => (true, t),
        None => (false, tag),
    };
    let mut c = tag.chars();
    let kind = c.next();
    let value = c.as_str();
    match kind {
        Some('b' | 'i' | 'u') => value.is_empty(),
        Some('c' | 'f' | 'k' | 's') if closing => value.is_empty(),
        Some('c' | 'k') => value.len() == 8 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        Some('s') => !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()),
        // Fonts have capitals: "<for you>" is words.
        Some('f') => value.len() <= 60 && value.starts_with(|c: char| !c.is_lowercase()),
        _ => false,
    }
}

fn strip_style(words: &str) -> String {
    let mut pieces = words.split('<');
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        match piece.split_once('>') {
            Some((tag, rest)) if is_style(tag) => out.push_str(rest),
            _ => {
                out.push('<');
                out.push_str(piece);
            }
        }
    }
    out
}

/// A heading the operator typed as the first line, and the words under it.
fn typed_heading(words: &str) -> Option<(String, String)> {
    let (first, rest) = words
        .trim_start()
        .split_once('\n')
        .unwrap_or((words.trim(), ""));
    let h = heading(first, &[]).filter(|_| first.trim_start().starts_with('['))?;
    Some((h.label.name, rest.to_owned()))
}

fn add_song(s: Song, name: &str, options: &ReadOptions, out: &mut Incoming) {
    let title = normalise(&strip_style(&s.title));
    if s.too_large {
        out.skipped.push(Skipped {
            source: name.to_owned(),
            title: (!title.is_empty()).then_some(title),
            reason: SkipReason::TooLarge,
        });
        return;
    }
    let mut removed = Vec::new();
    // What `Sequence` calls each verse. A tag or a number that is left out is the first.
    let mut codes: Vec<(char, String)> = Vec::new();
    let mut kept: Vec<Kept> = Vec::new();
    // Real books often leave the numbers out, so equal ones mean something only when others differ.
    let numbered = s
        .verses
        .iter()
        .any(|v| !matches!(v.number.as_str(), "" | "1"));
    for v in s.verses {
        let words = v.words.replace("\r\n", "\n").replace('\r', "\n");
        let words = take_chords(&strip_style(&words), &mut removed);
        let (letter, word) = v
            .tag
            .and_then(|t| TAGS.get(t))
            .copied()
            .unwrap_or(('v', "Verse"));
        let digits = !v.number.is_empty() && v.number.bytes().all(|b| b.is_ascii_digit());
        let number = if digits && v.number.len() < 10 {
            v.number
        } else {
            "1".to_owned()
        };
        // The same number again right after it, with other words, is the verse's next slide.
        if let (Some(code), Some(last)) = (codes.last(), kept.last_mut())
            && numbered
            && *code == (letter, number.clone())
            && !words.trim().is_empty()
            && !last.words.trim().is_empty()
            && words.trim() != last.words.trim()
            && typed_heading(&words).is_none()
        {
            last.words.push_str("\n\n");
            last.words.push_str(&words);
            continue;
        }
        codes.push((letter, number.clone()));
        kept.push(match typed_heading(&words) {
            Some((word, words)) if v.tag.is_none() => Kept {
                word,
                number: String::new(),
                words,
            },
            _ => Kept {
                word: word.to_owned(),
                number,
                words,
            },
        });
    }
    let writers = s.writers.iter().flat_map(|w| w.lines());
    let mut draft = Draft {
        title,
        aliases: s.alias.lines().map(str::to_owned).collect(),
        topics: s.topics.lines().map(str::to_owned).collect(),
        authors: writers.flat_map(split_authors).collect(),
        copyright: Some(s.copyright),
        ccli_number: Some(s.ccli),
        parts: name_parts(kept),
        ..Draft::default()
    };
    if s.order_index != "-1" {
        let order = s.sequence.to_lowercase();
        let steps: Vec<&str> = order
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .collect();
        set_order(&mut draft, &steps, |step| {
            let mut c = step.chars();
            let letter = c.next().unwrap_or_default();
            let number = if c.as_str().is_empty() {
                "1"
            } else {
                c.as_str()
            };
            let fits = |(l, n): &(char, String)| *l == letter && n == number;
            let found = codes.iter().enumerate().filter(|(_, code)| fits(code));
            found.map(|(i, _)| i).collect()
        });
    }
    add(draft, removed, name, options, out);
}

/// Goes to the songs of a songbook, just inside the list. `false` when it has none.
fn find_songs(r: &mut Reader<'_>) -> Read<bool> {
    if !r.enter('{')? {
        return Ok(false);
    }
    while let Some(name) = r.name()? {
        match name.as_str() {
            "Songs" => return r.enter('['),
            // Our own files.
            "hymns" | "format" => return Ok(false),
            _ => r.skip()?,
        }
    }
    Ok(false)
}

/// Whether text starting with `{` is a VideoPsalm songbook.
pub fn is_songbook(text: &str) -> bool {
    let mut r = Reader::new(text);
    if !matches!(find_songs(&mut r), Ok(true)) {
        return false;
    }
    // The first song tells; a file that ends before it does is one that was cut short.
    let mut song = || -> Read<bool> {
        if !r.another()? {
            return Ok(true);
        }
        if !r.enter('{')? {
            return Ok(false);
        }
        while let Some(name) = r.name()? {
            if matches!(name.as_str(), "Verses" | "Text" | "Guid") {
                return Ok(true);
            }
            r.skip()?;
        }
        Ok(false)
    };
    song().unwrap_or(true)
}

/// Whether it is one song from an agenda.
fn is_song(text: &str) -> bool {
    let mut r = Reader::new(text);
    let mut verses = || -> Read<bool> {
        if !r.enter('{')? {
            return Ok(false);
        }
        while let Some(name) = r.name()? {
            if name == "Verses" {
                return Ok(r.peek()? == '[');
            }
            r.skip()?;
        }
        Ok(false)
    };
    verses().unwrap_or(false)
}

/// Songs read before the file turns out to be damaged are kept.
pub fn read(
    text: &str,
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    let mut r = Reader::new(text);
    if !find_songs(&mut r)? {
        return Err(SkipReason::UnknownFormat);
    }
    let mut songs = 0;
    while r.another()? {
        if r.peek()? != '{' {
            r.skip()?;
            continue;
        }
        songs += 1;
        if songs > MAX_SONGS {
            return Err(SkipReason::TooLarge);
        }
        add_song(read_song(&mut r)?, name, options, out);
    }
    if songs == 0 {
        return Err(SkipReason::NoWords);
    }
    Ok(())
}

/// The last part of a name in a zip, or `None` for folders and what macOS adds.
fn file_part(name: &str) -> Option<&str> {
    let last = name.rsplit(['/', '\\']).next()?;
    (!last.is_empty() && !name.starts_with("__MACOSX/") && !last.starts_with('.')).then_some(last)
}

fn is_json(file: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, e)| e.eq_ignore_ascii_case("json"))
}

/// "Song_3.json" → 3.
fn agenda_place(file: &str) -> Option<u32> {
    let number = file.strip_prefix("Song_")?.strip_suffix(".json")?;
    number.parse().ok()
}

/// Whether a zip with these files holds a songbook. Only names are known here: it has to be an
/// agenda, or hold nothing but `.json`, and never the `songs.json` of a Rhema archive.
pub fn is_zip(names: &[String]) -> bool {
    let files: Vec<&str> = names.iter().filter_map(|n| file_part(n)).collect();
    !names.iter().any(|n| n == "songs.json")
        && !files.is_empty()
        && (files.iter().all(|f| is_json(f)) || files.iter().any(|f| agenda_place(f).is_some()))
}

/// Whether a file in the zip needs a password.
fn is_locked(bytes: &[u8]) -> bool {
    let Ok(mut z) = ZipArchive::new(Cursor::new(bytes)) else {
        return false;
    };
    (0..z.len().min(MAX_ENTRIES)).any(|i| z.by_index_raw(i).is_ok_and(|f| f.encrypted()))
}

pub fn read_zip(
    bytes: &[u8],
    names: &[String],
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    if is_locked(bytes) {
        return Err(SkipReason::Refused(
            "VideoPsalm locked this songbook. Turn off \"Compressed\" for it in VideoPsalm, then \
             choose it again"
                .into(),
        ));
    }
    let mut files: Vec<(u32, &str, &str)> = names
        .iter()
        .filter_map(|n| Some((n, file_part(n)?)))
        .filter(|(_, f)| is_json(f))
        .map(|(n, f)| (agenda_place(f).unwrap_or_default(), n.as_str(), f))
        .collect();
    if files.len() > MAX_ENTRIES {
        return Err(SkipReason::TooLarge);
    }
    // An agenda in the order it is shown; the rest as packed.
    files.sort_by_key(|(place, ..)| *place);
    let mut room = MAX_BUNDLE;
    let mut found = false;
    // The same song may be in an agenda twice.
    let mut seen = HashSet::new();
    for (_, path, file) in files {
        let mut one = || -> Read<()> {
            let bytes = unzip(bytes, path, MAX_JSON.min(room), true)?;
            room = room.saturating_sub(bytes.len());
            let text = decode(&bytes)?;
            if is_songbook(&text) {
                found = true;
                // An agenda also names the books its songs came from, without songs.
                match read(&text, name, options, out) {
                    Err(SkipReason::NoWords) => {}
                    r => r?,
                }
            } else if is_song(&text) {
                found = true;
                let song = read_song(&mut Reader::new(&text))?;
                if song.id.is_empty() || seen.insert(song.id.clone()) {
                    add_song(song, name, options, out);
                }
            }
            Ok(())
        };
        if let Err(reason) = one() {
            found = true;
            out.skipped.push(Skipped {
                source: name.to_owned(),
                title: Some(stem(file)),
                reason,
            });
        }
    }
    if found {
        Ok(())
    } else {
        Err(SkipReason::UnknownFormat)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write;

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::super::openlp::tests::{order, read_one, words};
    use super::*;
    use crate::exchange::{Format, Note, SourceFile, recognise};

    /// Every `Text` in a real file, joined; found without the reader above.
    pub fn source_text(bytes: &[u8]) -> Option<String> {
        let bytes = if bytes.starts_with(b"PK") {
            let mut z = ZipArchive::new(Cursor::new(bytes)).ok()?;
            let mut all = Vec::new();
            std::io::copy(&mut z.by_index(0).ok()?, &mut all).ok()?;
            all
        } else {
            bytes.to_vec()
        };
        let text = decode(&bytes)
            .ok()
            .filter(|t| t.trim_start().starts_with('{'))?;
        let plain = text.replace("\\\"", "'").replace("\"Text\"", "Text");
        // The last one is the name of the book.
        let mut found: Vec<&str> = plain.split("Text:").skip(1).collect();
        found.pop();
        let inside = found
            .iter()
            .filter_map(|t| t.trim_start().strip_prefix('"')?.split('"').next());
        Some(strip_style(&inside.collect::<Vec<_>>().join("\n")))
    }

    const BOOK: &str = "\u{feff}{Abbreviation:\"HB\",Style:{Body:{FontSize:-10,Fill:{Color:\"a}]\"}},List:[[1,{A:2}],[]]},VersionDate:2012-10-12T10:20:30,\r
Songs:[{ID:3,Composer:\"Ben Ade\",Author:\"Ada Obi, Tolu Ojo\",Capo:-1,Copyright:\"© 2020\r
Test Songs\",Theme:\"Rivers\r
Ọpẹ́\",CCLI:\"77\",Alias:\"The Road\",Memo1:\"not\r
wanted\",Guid:\"a\",Verses:[{\r
Text:\"[G]The river: {runs}, \\\"on\\\"\r
be[D/F#]side the \\\\ road\r
[Em] [C]\r
and on\"},{Tag:1,Style:{Text:\"no\"},Text:\"<b><fArial Black><s1384>Sing it</s></f></b> over\"},{ID:2,\r
Text:\"Ọ́dọ̀ ńṣàn\r
ẹ jẹ́ ká kọrin\"}],IsAudioFileEnabled:1,Sequence:\"V1 C V2 C1\",VerseOrderIndex:0,\r
Text:\"River Song\"},{Guid:\"b\",Verses:[{Text:\"Up the hill\"},{Tag:1,Text:\"Hold on\"},{ID:2,Text:\"Down the hill\"},{Tag:1,Text:\"Hold on\"},{Tag:8,Text:\"[G] [D]\"}],Sequence:\"V1\",VerseOrderIndex:-1,Text:\"Hill Song\"},{Text:\"Silent Song\",Verses:[]},5,{Verses:[{Text:\"[Chorus]\r
All together\"},{Text:\"Then alone\"}],Sequence:\"V1 X9\",Text:\"Typed\",null:\"Old name\"}],Guid:\"x\",\r
Text:\"Harbour Book\"}\r\n";

    fn check_book(all: &Incoming) {
        let titles: Vec<_> = all.songs.iter().map(|s| s.song.title.as_str()).collect();
        assert_eq!(titles, ["River Song", "Hill Song", "Typed"]);
        let s = &all.songs[0].song;
        assert_eq!(order(s), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
        assert_eq!(
            words(s, "Verse 1"),
            "The river: {runs}, \"on\"/Beside the \\ road|And on"
        );
        assert_eq!(words(s, "Chorus"), "Sing it over");
        assert_eq!(words(s, "Verse 2"), "Ọ́dọ̀ ńṣàn/Ẹ jẹ́ ká kọrin");
        assert_eq!(s.credits.authors, ["Ada Obi", "Tolu Ojo", "Ben Ade"]);
        assert_eq!(s.credits.copyright.as_deref(), Some("2020 Test Songs"));
        assert_eq!(s.credits.ccli_number.as_deref(), Some("77"));
        assert_eq!(s.credits.hymn, None);
        assert_eq!(s.topics, ["Rivers", "Ọpẹ́"]);
        assert_eq!(s.aliases, ["The Road"]);
        let chords: Vec<_> = all.songs[0].removed.iter().map(|r| &r.text).collect();
        assert_eq!(chords, ["G", "D/F#", "Em", "C"]);
        assert_eq!(
            order(&all.songs[1].song),
            ["Verse 1", "Chorus", "Verse 2", "Chorus"]
        );
        assert_eq!(order(&all.songs[2].song), ["Chorus", "Verse 1"]);
        assert_eq!(all.songs[2].notes, [Note::OrderIgnored]);
        assert_eq!(all.skipped.len(), 1);
        assert_eq!(all.skipped[0].title.as_deref(), Some("Silent Song"));
        assert_eq!(all.skipped[0].reason, SkipReason::NoWords);
    }

    fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            z.start_file(*name, SimpleFileOptions::default()).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn format(bytes: &[u8]) -> Option<Format> {
        recognise(&SourceFile {
            name: "x".into(),
            bytes: bytes.to_vec(),
        })
    }

    #[test]
    fn a_songbook() {
        assert_eq!(format(BOOK.as_bytes()), Some(Format::VideoPsalm));
        check_book(&read_one("book.json", BOOK.as_bytes()));
        let packed = zip(&[("Songs.json", BOOK)]);
        assert_eq!(format(&packed), Some(Format::VideoPsalm));
        check_book(&read_one("book.vpc", &packed));
    }

    #[test]
    fn real_json() {
        let v = serde_json::json!({"Songs": [{
            "Text": "Tidy", "Capo": null, "Read": true, "Tempo": 1.5e2,
            "Verses": [{"Tag": 3, "ID": 1, "Text": "One line\nTwo 🎵 lines"}]
        }]});
        for text in [
            v.to_string(),
            serde_json::to_string_pretty(&v)
                .unwrap()
                .replace('🎵', "\\ud83c\\udfb5"),
        ] {
            let all = read_one("tidy.json", text.as_bytes());
            assert_eq!(all.songs[0].song.title, "Tidy");
            assert_eq!(words(&all.songs[0].song, "Bridge"), "One line/Two 🎵 lines");
        }
    }

    #[test]
    fn a_verse_over_two_slides() {
        let book = "{Songs:[{Text:\"Split\",Verses:[{Text:\"One\"},{ID:2,Text:\"Two\"},{ID:2,Text:\"And more\"},{ID:2,Text:\"And more\"},{ID:3,Text:\"Three\"}]},{Text:\"Bare\",Verses:[{Text:\"One\"},{Text:\"Two\"}]}]}";
        let all = read_one("book.json", book.as_bytes());
        let s = &all.songs[0].song;
        assert_eq!(words(s, "Verse 2"), "Two|And more|And more");
        assert_eq!(order(s), ["Verse 1", "Verse 2", "Verse 3"]);
        assert_eq!(order(&all.songs[1].song), ["Verse 1", "Verse 2"]);
    }

    #[test]
    fn an_agenda() {
        let one = "{Guid:\"g1\",Text:\"First\",Verses:[{Text:\"One\"}]}";
        let packed = zip(&[
            ("Version.json", "2"),
            ("Song_10.json", "{Text:\"Last\",Verses:[{Text:\"Ten\"}]}"),
            ("SongBook_1.json", "{Guid:\"b\",Text:\"Book\",Songs:[]}"),
            ("Song_2.json", one),
            ("Song_3.json", one),
            ("Song_4.json", "{Text:\"Cut\",Verses:[{Te"),
            ("sea.jpg", "x"),
        ]);
        let all = read_one("sunday.vpagd", &packed);
        let titles: Vec<_> = all.songs.iter().map(|s| s.song.title.as_str()).collect();
        assert_eq!(titles, ["First", "Last"]);
        assert_eq!(all.skipped.len(), 1);
    }

    #[test]
    fn leaves_other_files_alone() {
        for text in [
            r#"{"hymns": {"1": {"Songs": [{"Text": "x"}]}}}"#,
            r#"{"hymns": [], "Songs": [{"Text": "x"}]}"#,
            r#"{"format": "rhema.songs", "Songs": [{"Text": "x"}]}"#,
            r#"{"songs": [{"title": "x"}]}"#,
            r#"{"Songs": [{"title": "x"}]}"#,
            r#"{"Songs": "x"}"#,
            "{",
        ] {
            assert!(!is_songbook(text), "{text}");
        }
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(!is_zip(&names(&["songs.json", "themes/night.json"])));
        assert!(!is_zip(&names(&["readme.txt", "data.json"])));
        assert!(!is_zip(&[]));
        assert!(is_zip(&names(&[
            "Books/",
            "Books/A.json",
            "__MACOSX/._A.json"
        ])));
        let other = read_one("x.zip", &zip(&[("data.json", r#"{"a": 1}"#)]));
        assert_eq!(other.skipped[0].reason, SkipReason::UnknownFormat);
    }

    #[test]
    fn a_locked_songbook_says_what_to_do() {
        let mut packed = zip(&[("Songs.json", BOOK)]);
        // The "needs a password" bit, in both headers.
        for (mark, at) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
            let start = packed.windows(4).position(|w| w == mark).unwrap();
            packed[start + at] |= 1;
        }
        let all = read_one("book.vpc", &packed);
        assert!(matches!(all.skipped[0].reason, SkipReason::Refused(_)));
    }

    #[test]
    fn cut_short_anywhere() {
        let whole = BOOK.trim_end().len();
        for n in 0..BOOK.len() {
            let all = read_one("book.json", &BOOK.as_bytes()[..n]);
            if n < whole - "\"Harbour Book\"}".len() - 60 {
                // What was read before the end is kept, and the loss is said.
                assert!(!all.skipped.is_empty() || n < 4, "{n}");
            }
        }
        let packed = zip(&[("Songs.json", BOOK)]);
        for n in 0..packed.len() {
            read_one("book.vpc", &packed[..n]);
        }
        for n in 0..BOOK.len() {
            for swap in *br#""}]{,\"# {
                let mut bad = BOOK.as_bytes().to_vec();
                bad[n] = swap;
                read_one("book.json", &bad);
            }
        }
    }

    #[test]
    fn deep_and_large() {
        let deep = "[{a:".repeat(200_000);
        let close = "}]".repeat(200_000);
        let book = format!(
            "{{Style:{deep}1{close},Songs:[{{Text:\"Deep\",Verses:[{{S:{deep}1{close},Text:\"Still here\"}}]}}]}}"
        );
        assert_eq!(read_one("d.json", book.as_bytes()).songs.len(), 1);
        let open = format!("{{Songs:[{{Text:\"Deep\",Verses:{deep}");
        assert_eq!(read_one("d.json", open.as_bytes()).skipped.len(), 1);
        let long = "la ".repeat(MAX_WORDS / 2);
        let many = "{Text:\"x\"},".repeat(MAX_PARTS + 1);
        let book = format!(
            "{{Songs:[{{Text:\"Long\",Verses:[{{Text:\"{long}\"}}]}},{{Verses:[{many}],Text:\"Many\"}},{{Text:\"Short\",Verses:[{{Text:\"Yes\"}}]}}]}}"
        );
        let all = read_one("l.json", book.as_bytes());
        assert_eq!(all.songs.len(), 1);
        let why: Vec<_> = all.skipped.iter().map(|s| &s.reason).collect();
        assert_eq!(why, [&SkipReason::TooLarge, &SkipReason::TooLarge]);
        // A reading kept a line a slide has more parts than a song may have groups.
        let lines: Vec<_> = (1..=150)
            .map(|n| format!("{{ID:{n},Text:\"Line of the day {}\"}}", "a".repeat(n)))
            .collect();
        let book = format!(
            "{{Songs:[{{Text:\"Reading\",Verses:[{}]}}]}}",
            lines.join(",")
        );
        let all = read_one("r.json", book.as_bytes());
        assert_eq!(all.songs[0].song.slide_count(), 150, "{:?}", all.skipped);
    }
}
