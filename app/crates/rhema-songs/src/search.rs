//! Song search (SONG-51, SONG-52, SONG-127): an in-memory index scanned on every keystroke.
//!
//! The library is small (5,000 songs are about 5 MB of folded words), so a plain scan answers in a
//! few milliseconds and finds phrases that run across line breaks, which a word index does not.
//! A clone is cheap and never blocks the store: songs are shared, not copied.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use memchr::memmem::Finder;

use crate::fold::{FoldMap, fold, squash};
use crate::model::{HymnNumber, LibraryId, Rights, Song, SongId};

/// Results shown before "Show more".
pub const PAGE: usize = 50;

/// Hymns are kept apart from the church's other songs, which they would bury.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shelf {
    #[default]
    All,
    /// Everything that is not in a hymn book.
    Songs,
    Hymnals,
}

#[derive(Clone, Debug)]
pub struct Query {
    pub text: String,
    pub shelf: Shelf,
    /// Only songs of this library or hymn book.
    pub library: Option<LibraryId>,
    /// Only songs with this topic (compared folded).
    pub topic: Option<String>,
    pub offset: usize,
    pub limit: usize,
}

impl Query {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            shelf: Shelf::All,
            library: None,
            topic: None,
            offset: 0,
            limit: PAGE,
        }
    }
}

/// Why a song was found, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Matched {
    /// The whole title, other title, hymn number or CCLI number.
    Exact,
    TitleStart,
    /// The start of a hymn number ("20" for 202).
    NumberStart,
    /// Words inside the title.
    Title,
    Author,
    Topic,
    /// The words sung in this order, even across a line break.
    Lyrics,
    /// Every word is somewhere in the song.
    Words,
    /// The search was empty: every song, by title.
    Listed,
}

/// Text with the byte ranges to highlight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    pub text: String,
    pub ranges: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub song: SongId,
    pub title: Marked,
    /// The singer, then every writer, to tell songs with the same title apart.
    pub by: Option<Marked>,
    /// The first line sung, for songs with neither.
    pub opening: Option<String>,
    pub hymn: Option<HymnNumber>,
    /// The hymn book's full name, so that three different 202s can be told apart.
    pub book: Option<String>,
    pub rights: Rights,
    pub matched: Matched,
    /// The matching lyric line, for [`Matched::Lyrics`] and [`Matched::Words`].
    pub line: Option<Marked>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub hits: Vec<Hit>,
    /// All matches, listed or not.
    pub total: usize,
}

#[derive(Debug)]
struct Entry {
    id: SongId,
    title: String,
    by: Option<String>,
    hymn: Option<HymnNumber>,
    rights: Rights,
    /// Folded title first, then the folded aliases.
    titles: Vec<String>,
    squashed: Vec<String>,
    ccli: String,
    /// "ghs202" and "202".
    numbers: Vec<String>,
    authors: String,
    topics: Vec<String>,
    topic_names: Vec<String>,
    /// Folded lyric lines joined by single spaces.
    words: String,
    /// Where each line starts in `words`, with the line as sung.
    lines: Vec<(usize, String)>,
}

/// "Harbour Choir · Ada Obi, Femi Cole". Someone who sings what they wrote is named once.
fn people(song: &Song) -> String {
    let (singer, writers) = (&song.credits.singer, song.credits.authors.join(", "));
    match singer {
        Some(s) if writers.is_empty() || fold(s) == fold(&writers) => s.clone(),
        Some(s) => format!("{s} \u{b7} {writers}"),
        None => writers,
    }
}

impl Entry {
    fn new(song: &Song) -> Self {
        let mut words = String::new();
        let mut lines = Vec::new();
        for l in song
            .groups()
            .iter()
            .flat_map(|g| g.slides.iter().flat_map(|s| &s.lines))
        {
            let f = fold(l);
            if f.is_empty() {
                continue;
            }
            if !words.is_empty() {
                words.push(' ');
            }
            lines.push((words.len(), l.clone()));
            words.push_str(&f);
        }
        let named = || std::iter::once(&song.title).chain(&song.aliases);
        let numbers = song.credits.hymn.as_ref().map_or_else(Vec::new, |h| {
            let mut n = vec![squash(&h.number)];
            if h.book.is_some() {
                n.push(squash(&h.label()));
            }
            n
        });
        Self {
            id: song.id,
            title: song.title.clone(),
            by: Some(people(song)).filter(|p| !p.is_empty()),
            hymn: song.credits.hymn.clone(),
            rights: song.credits.rights,
            titles: named().map(|t| fold(t)).collect(),
            squashed: named().map(|t| squash(t)).collect(),
            ccli: squash(song.credits.ccli_number.as_deref().unwrap_or_default()),
            numbers,
            authors: fold(&people(song)),
            topics: song.topics.iter().map(|t| fold(t)).collect(),
            topic_names: song.topics.clone(),
            words,
            lines,
        }
    }

    fn is_on(&self, shelf: Shelf) -> bool {
        let hymn = self.hymn.as_ref().is_some_and(|h| h.book.is_some());
        match shelf {
            Shelf::All => true,
            Shelf::Songs => !hymn,
            Shelf::Hymnals => hymn,
        }
    }

    fn line_at(&self, at: usize) -> Option<(usize, &str)> {
        let i = self.lines.partition_point(|(s, _)| *s <= at);
        let (start, text) = self.lines.get(i.checked_sub(1)?)?;
        Some((*start, text))
    }
}

/// The query, folded once.
struct Needle<'a> {
    text: &'a str,
    squashed: String,
    /// "202" for "Hymn 202", "No. 202" and "#202".
    number: Option<String>,
    phrase: Finder<'a>,
    words: Vec<Finder<'a>>,
}

/// The first match that starts a word.
fn find_word(finder: &Finder<'_>, hay: &str) -> Option<usize> {
    let bytes = hay.as_bytes();
    finder
        .find_iter(bytes)
        .find(|&at| at == 0 || bytes.get(at - 1) == Some(&b' '))
}

impl<'a> Needle<'a> {
    fn new(folded: &'a str) -> Self {
        let number = ["hymn ", "number ", "no ", "song "]
            .iter()
            .find_map(|p| folded.strip_prefix(p))
            .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))
            .map(|r| r.replace(' ', ""));
        Self {
            text: folded,
            squashed: folded.replace(' ', ""),
            number,
            phrase: Finder::new(folded),
            words: folded.split(' ').map(Finder::new).collect(),
        }
    }

    /// How a song matches, and where in its words.
    fn matches(&self, e: &Entry) -> Option<(Matched, usize)> {
        let q = self.squashed.as_str();
        let same = |n: &String| n == q || Some(n) == self.number.as_ref();
        if e.squashed.iter().any(|t| t == q)
            || e.numbers.iter().any(same)
            || (!e.ccli.is_empty()
                && (e.ccli == q || self.text.strip_prefix("ccli ") == Some(&e.ccli)))
        {
            return Some((Matched::Exact, 0));
        }
        if e.titles.iter().any(|t| t.starts_with(self.text))
            || e.squashed.iter().any(|t| t.starts_with(q))
        {
            return Some((Matched::TitleStart, 0));
        }
        let digit = q.ends_with(|c: char| c.is_ascii_digit());
        if digit && e.numbers.iter().any(|n| n.starts_with(q)) {
            return Some((Matched::NumberStart, 0));
        }
        let found = |hay: &str| find_word(&self.phrase, hay).is_some();
        if e.titles.iter().any(|t| found(t)) {
            return Some((Matched::Title, 0));
        }
        if found(&e.authors) {
            return Some((Matched::Author, 0));
        }
        if e.topics.iter().any(|t| found(t)) {
            return Some((Matched::Topic, 0));
        }
        if let Some(at) = find_word(&self.phrase, &e.words) {
            return Some((Matched::Lyrics, at));
        }
        (self.words.len() > 1
            && self.words.iter().all(|w| {
                find_word(w, &e.words).is_some()
                    || e.titles.iter().any(|t| find_word(w, t).is_some())
                    || find_word(w, &e.authors).is_some()
                    || e.topics.iter().any(|t| find_word(w, t).is_some())
                    || e.numbers.iter().any(|n| n.as_bytes() == w.needle())
            }))
        .then_some((Matched::Words, 0))
    }

    /// Marks each word of the query where it starts a word of `text`.
    fn mark_words(&self, text: &str) -> Marked {
        let map = FoldMap::new(text);
        let mut ranges: Vec<Range<usize>> = Vec::new();
        if let Some(at) = find_word(&self.phrase, &map.text) {
            ranges.extend(map.original(at..at + self.text.len(), text));
        } else {
            for w in &self.words {
                if let Some(at) = find_word(w, &map.text) {
                    ranges.extend(map.original(at..at + w.needle().len(), text));
                }
            }
        }
        Marked {
            text: text.to_owned(),
            ranges: merge(ranges),
        }
    }

    fn line(&self, e: &Entry, matched: Matched, at: usize) -> Option<Marked> {
        match matched {
            Matched::Lyrics => {
                let (start, text) = e.line_at(at)?;
                let map = FoldMap::new(text);
                let from = at - start;
                let to = (from + self.text.len()).min(map.text.len());
                Some(Marked {
                    text: text.to_owned(),
                    ranges: map.original(from..to, text).into_iter().collect(),
                })
            }
            Matched::Words => e
                .lines
                .iter()
                .map(|(_, l)| self.mark_words(l))
                .rev()
                .max_by_key(|m| m.ranges.iter().map(Range::len).sum::<usize>())
                .filter(|m| !m.ranges.is_empty()),
            _ => None,
        }
    }
}

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// "202" < "202b" < "1001": by number, then by what follows.
fn number_key(h: Option<&HymnNumber>) -> (u64, &str) {
    let n = h.map_or("", |h| h.number.as_str());
    let digits = n.bytes().take_while(u8::is_ascii_digit).count();
    let (head, tail) = n.split_at(digits);
    (head.parse().unwrap_or(u64::MAX), tail)
}

/// The searchable library.
#[derive(Clone, Debug, Default)]
pub struct SearchIndex {
    songs: HashMap<SongId, Arc<Entry>>,
    members: HashMap<LibraryId, Arc<HashSet<SongId>>>,
    /// Folded book code → full name.
    books: HashMap<String, String>,
}

impl SearchIndex {
    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub fn count(&self, shelf: Shelf) -> usize {
        self.songs.values().filter(|e| e.is_on(shelf)).count()
    }

    pub fn put(&mut self, song: &Song) {
        self.songs.insert(song.id, Arc::new(Entry::new(song)));
    }

    pub fn remove(&mut self, song: SongId) {
        self.songs.remove(&song);
    }

    pub(crate) fn set_libraries(
        &mut self,
        members: HashMap<LibraryId, HashSet<SongId>>,
        books: HashMap<String, String>,
    ) {
        self.members = members.into_iter().map(|(k, v)| (k, Arc::new(v))).collect();
        self.books = books;
    }

    /// Topics with how many songs have them, by name.
    pub fn topics(&self, library: Option<LibraryId>) -> Vec<(String, usize)> {
        let mut out: BTreeMap<&str, (&str, usize)> = BTreeMap::new();
        for e in self
            .songs
            .values()
            .filter(|e| self.in_library(e.id, library))
        {
            for (key, name) in e.topics.iter().zip(&e.topic_names) {
                let slot = out.entry(key).or_insert((name, 0));
                // The same spelling is shown whichever song is read first.
                slot.0 = slot.0.min(name);
                slot.1 += 1;
            }
        }
        out.into_values().map(|(n, c)| (n.to_owned(), c)).collect()
    }

    fn in_library(&self, song: SongId, library: Option<LibraryId>) -> bool {
        library.is_none_or(|l| self.members.get(&l).is_some_and(|m| m.contains(&song)))
    }

    pub fn search(&self, query: &Query) -> Page {
        let folded = fold(&query.text);
        if folded.is_empty() && !query.text.trim().is_empty() {
            // Only punctuation: nothing can match.
            return Page::default();
        }
        let topic = query.topic.as_deref().map(fold);
        let needle = Needle::new(&folded);
        let mut found: Vec<(Matched, usize, &Entry)> = self
            .songs
            .values()
            .map(Arc::as_ref)
            .filter(|e| e.is_on(query.shelf))
            .filter(|e| self.in_library(e.id, query.library))
            .filter(|e| topic.as_ref().is_none_or(|t| e.topics.contains(t)))
            .filter_map(|e| {
                if folded.is_empty() {
                    return Some((Matched::Listed, 0, e));
                }
                needle.matches(e).map(|(m, at)| (m, at, e))
            })
            .collect();
        // Inside a hymn book the plain list is in book order.
        let by_number = folded.is_empty()
            && query.library.is_some()
            && found.iter().all(|(_, _, e)| e.hymn.is_some());
        found.sort_by(|(ma, _, a), (mb, _, b)| {
            let numbers = || number_key(a.hymn.as_ref()).cmp(&number_key(b.hymn.as_ref()));
            ma.cmp(mb)
                .then_with(|| {
                    if by_number || *ma == Matched::NumberStart {
                        numbers()
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| a.titles.first().cmp(&b.titles.first()))
                .then_with(numbers)
                .then_with(|| a.id.cmp(&b.id))
        });
        let hits = found
            .iter()
            .skip(query.offset)
            .take(query.limit)
            .map(|&(matched, at, e)| Hit {
                song: e.id,
                title: match matched {
                    Matched::Lyrics | Matched::Listed => Marked {
                        text: e.title.clone(),
                        ranges: Vec::new(),
                    },
                    _ => needle.mark_words(&e.title),
                },
                by: e.by.as_ref().map(|a| match matched {
                    Matched::Author | Matched::Words => needle.mark_words(a),
                    _ => Marked {
                        text: a.clone(),
                        ranges: Vec::new(),
                    },
                }),
                opening: e.lines.first().map(|(_, l)| l.clone()),
                hymn: e.hymn.clone(),
                book: e
                    .hymn
                    .as_ref()
                    .and_then(|h| h.book.as_ref())
                    .and_then(|b| self.books.get(&squash(b)).cloned()),
                rights: e.rights,
                matched,
                line: needle.line(e, matched, at),
            })
            .collect();
        Page {
            hits,
            total: found.len(),
        }
    }

    /// Songs with this title, for "In your songs" and import clashes.
    pub fn with_title(&self, title: &str) -> Vec<SongId> {
        let key = squash(title);
        let mut out: Vec<SongId> = self
            .songs
            .values()
            .filter(|e| e.squashed.first() == Some(&key))
            .map(|e| e.id)
            .collect();
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{ParseOptions, parse};

    fn song(title: &str, number: Option<(&str, &str)>, words: &str) -> Song {
        let mut s = Song::new(title, &parse(words, &ParseOptions::default()));
        s.credits.hymn = number.map(|(b, n)| HymnNumber {
            book: (!b.is_empty()).then(|| b.to_owned()),
            number: n.to_owned(),
        });
        s
    }

    fn index() -> SearchIndex {
        let mut i = SearchIndex::default();
        let mut a = song(
            "Lantern on the River",
            Some(("GHS", "202")),
            "Shine for the lost\nTill the morning wind",
        );
        a.credits.authors = vec!["Ada Obi".into()];
        a.credits.ccli_number = Some("7654321".into());
        a.topics = vec!["Guidance".into()];
        let mut b = song("Morning Wind", Some(("SOP", "202")), "Blow over the valley");
        b.aliases = vec!["Song of the Valley".into()];
        b.topics = vec!["guidance".into(), "Dawn".into()];
        let c = song(
            "Orin Ọlọ́run",
            Some(("SOP", "2020")),
            "Ẹ yin Ọlọ́run wa\nLantern of old",
        );
        let d = song("Lantern", None, "Quiet hills");
        for s in [&a, &b, &c, &d] {
            i.put(s);
        }
        i.set_libraries(
            HashMap::new(),
            [("ghs", "Gospel Book"), ("sop", "Praise Book")]
                .map(|(a, b)| (a.into(), b.into()))
                .into(),
        );
        i
    }

    fn titles(text: &str) -> Vec<(String, Matched)> {
        let p = index().search(&Query::new(text));
        p.hits
            .into_iter()
            .map(|h| (h.title.text, h.matched))
            .collect()
    }

    fn found(text: &str) -> Vec<String> {
        titles(text).into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn songs_with_the_same_title_show_who_wrote_them() {
        let mut i = SearchIndex::default();
        for (by, words) in [
            (&["Ada Obi", "Femi Cole"][..], "Grace at the river"),
            (&["Tunde Bello"][..], "Grace on the mountain"),
            (&[][..], "Quiet is the evening"),
        ] {
            let mut s = song("Goodness", None, words);
            s.credits.authors = by.iter().map(|a| (*a).to_owned()).collect();
            i.put(&s);
        }
        let who = |text: &str| {
            let hits = i.search(&Query::new(text)).hits.into_iter();
            let mut out: Vec<_> = hits.map(|h| h.by.map(|a| a.text)).collect();
            out.sort();
            out
        };
        let (ada, tunde) = (
            Some("Ada Obi, Femi Cole".into()),
            Some("Tunde Bello".into()),
        );
        assert_eq!(who("goodness"), [None, ada.clone(), tunde.clone()]);
        assert_eq!(
            who("grace"),
            [ada.clone(), tunde.clone()],
            "also when the words matched"
        );
        assert_eq!(who("goodness femi"), [ada]);
        assert_eq!(who("goodness bello"), [tunde]);
        let hit = &i.search(&Query::new("evening")).hits[0];
        assert_eq!(hit.opening.as_deref(), Some("Quiet is the evening"));
        let by = i.search(&Query::new("femi")).hits.remove(0).by.unwrap();
        assert_eq!(&by.text[by.ranges[0].clone()], "Femi");

        let mut s = song("Goodness", None, "Sung by many");
        s.credits.singer = Some("Harbour Choir".into());
        i.put(&s);
        assert_eq!(
            i.search(&Query::new("goodness harbour")).hits[0]
                .by
                .as_ref()
                .unwrap()
                .text,
            "Harbour Choir"
        );
        s.credits.authors = vec!["Ada Obi".into()];
        assert_eq!(people(&s), "Harbour Choir \u{b7} Ada Obi");
        s.credits.authors = vec!["Harbour Choir".into()];
        assert_eq!(people(&s), "Harbour Choir");
    }

    #[test]
    fn hymns_and_other_songs_are_on_their_own_shelves() {
        let i = index();
        let on = |shelf| {
            let p = i.search(&Query {
                shelf,
                ..Query::new("lantern")
            });
            p.hits.iter().filter(|h| h.hymn.is_some()).count() * 10 + p.total
        };
        let (all, songs, hymns) = (on(Shelf::All), on(Shelf::Songs), on(Shelf::Hymnals));
        assert_eq!(songs, 1);
        assert_eq!(hymns, all - 1);
        assert_eq!(i.count(Shelf::Songs) + i.count(Shelf::Hymnals), i.len());
    }

    #[test]
    fn ranks_exact_then_title_then_lyrics() {
        assert_eq!(
            titles("lantern"),
            [
                ("Lantern".into(), Matched::Exact),
                ("Lantern on the River".into(), Matched::TitleStart),
                ("Orin Ọlọ́run".into(), Matched::Lyrics),
            ]
        );
        assert_eq!(
            titles("morning wind"),
            [
                ("Morning Wind".into(), Matched::Exact),
                ("Lantern on the River".into(), Matched::Lyrics),
            ]
        );
        assert_eq!(
            titles("river"),
            [("Lantern on the River".into(), Matched::Title)]
        );
        assert_eq!(titles("song of the valley")[0].1, Matched::Exact);
    }

    #[test]
    fn numbers_with_and_without_the_book() {
        for q in ["GHS 202", "ghs202", "g.h.s. 202"] {
            assert_eq!(found(q), ["Lantern on the River"], "{q}");
        }
        let p = index().search(&Query::new("202"));
        let got: Vec<_> = p
            .hits
            .iter()
            .map(|h| (h.hymn.as_ref().unwrap().label(), h.book.clone().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("GHS 202".into(), "Gospel Book".into()),
                ("SOP 202".into(), "Praise Book".into()),
                ("SOP 2020".into(), "Praise Book".to_owned()),
            ]
        );
        assert_eq!(found("hymn 202").len(), 2);
        assert_eq!(found("7654321"), ["Lantern on the River"]);
        assert_eq!(found("CCLI 7654321"), ["Lantern on the River"]);
        assert_eq!(titles("sop 20").len(), 2);
    }

    #[test]
    fn diacritics_and_punctuation_do_not_matter() {
        assert_eq!(found("Olorun"), ["Orin Ọlọ́run"]);
        assert_eq!(found("ọlọrun"), ["Orin Ọlọ́run"]);
        assert_eq!(found("LANTERN, on: the river!"), ["Lantern on the River"]);
    }

    #[test]
    fn lyric_match_shows_the_line_with_its_words_marked() {
        let p = index().search(&Query::new("yin olorun"));
        let line = p.hits[0].line.clone().unwrap();
        assert_eq!(line.text, "Ẹ yin Ọlọ́run wa");
        assert_eq!(&line.text[line.ranges[0].clone()], "yin Ọlọ́run");
        // Across a line break the first line is shown.
        let p = index().search(&Query::new("the lost till the"));
        let line = p.hits[0].line.clone().unwrap();
        assert_eq!(&line.text[line.ranges[0].clone()], "the lost");
        // Words in another order.
        let p = index().search(&Query::new("lost shine obi"));
        assert_eq!(p.hits[0].matched, Matched::Words);
        let line = p.hits[0].line.clone().unwrap();
        let marked: Vec<_> = line.ranges.iter().map(|r| &line.text[r.clone()]).collect();
        assert_eq!(marked, ["Shine", "lost"]);
        // A match must start a word.
        assert!(found("antern").is_empty());
    }

    #[test]
    fn authors_and_topics() {
        assert_eq!(
            titles("ada ob"),
            [("Lantern on the River".into(), Matched::Author)]
        );
        assert_eq!(titles("guidance").len(), 2);
        assert_eq!(titles("dawn"), [("Morning Wind".into(), Matched::Topic)]);
        let mut q = Query::new("");
        q.topic = Some("GUIDANCE".into());
        assert_eq!(index().search(&q).total, 2);
        assert_eq!(
            index().topics(None),
            [("Dawn".to_owned(), 1), ("Guidance".to_owned(), 2)]
        );
    }

    #[test]
    fn empty_and_odd_queries() {
        let p = index().search(&Query::new("  "));
        assert_eq!((p.total, p.hits[0].title.text.as_str()), (4, "Lantern"));
        assert_eq!(index().search(&Query::new("?!")).total, 0);
        let mut q = Query::new("");
        (q.offset, q.limit) = (3, 50);
        let p = index().search(&q);
        assert_eq!((p.total, p.hits.len()), (4, 1));
        q.offset = 99;
        assert_eq!(index().search(&q).hits.len(), 0);
        found(&"long ".repeat(10_000));
        found("\u{0}\u{301}ọ");
    }
}
