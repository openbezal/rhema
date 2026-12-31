//! Singers and the titles of their songs, for Find online's "By singer" (SONG-139). Titles and
//! page addresses only: the words are looked up one song at a time, when a song is picked.
//!
//! `data/singers.txt` has a line `@kind<TAB>name` for each singer, then one line per song:
//! `title<TAB>who sings it, when that is not the singer's own name<TAB>pages`, where the pages are
//! `c:` (CeeNaija) or `a:` (AfricanGospelLyrics) and a path, with spaces between them.

use std::sync::LazyLock;

use crate::fold::fold;
use crate::online::{Page, Site, Wanted};

static ALL: LazyLock<Vec<Singer>> = LazyLock::new(|| read(include_str!("../data/singers.txt")));

#[derive(Clone, Debug, PartialEq)]
pub struct Singer {
    pub name: String,
    /// "Afro gospel", "Worship", …
    pub kind: String,
    pub songs: Vec<Title>,
    folded: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    pub title: String,
    /// For a family of groups: the one that sings this song.
    pub by: Option<String>,
    pages: Vec<Page>,
    folded: String,
}

/// By kind, then by name, each singer's songs in order of title.
pub fn all() -> &'static [Singer] {
    &ALL
}

impl Singer {
    /// What to look for when a song is picked.
    pub fn wanted(&self, song: &Title) -> Wanted {
        Wanted {
            title: song.title.clone(),
            singer: song.by.as_ref().unwrap_or(&self.name).clone(),
            pages: song.pages.clone(),
        }
    }

    pub fn is_named(&self, folded: &str) -> bool {
        self.folded.contains(folded)
    }

}

impl Title {
    pub fn has(&self, folded: &str) -> bool {
        self.folded.contains(folded)
    }
}

/// Positions in [`all`] of the singers with that name or with a song of that title. Those with the
/// name come first.
pub fn search(text: &str) -> Vec<usize> {
    let want = fold(text);
    let (mut named, mut with_song) = (Vec::new(), Vec::new());
    for (i, s) in ALL.iter().enumerate() {
        if s.is_named(&want) {
            named.push(i);
        } else if s.songs.iter().any(|t| t.has(&want)) {
            with_song.push(i);
        }
    }
    named.append(&mut with_song);
    named
}

fn read(data: &str) -> Vec<Singer> {
    let mut out: Vec<Singer> = Vec::new();
    for line in data.lines().filter(|l| !l.is_empty()) {
        if let Some((kind, name)) = line.strip_prefix('@').and_then(|l| l.split_once('\t')) {
            out.push(Singer { name: name.into(), kind: kind.into(), songs: Vec::new(), folded: fold(name) });
            continue;
        }
        let mut cells = line.split('\t');
        let (Some(title), Some(singer)) = (cells.next(), out.last_mut()) else { continue };
        let by = cells.next().filter(|b| !b.is_empty()).map(Into::into);
        let pages = cells.next().unwrap_or_default().split_whitespace().filter_map(page).collect();
        singer.songs.push(Title { title: title.into(), by, pages, folded: fold(title) });
    }
    out
}

fn page(p: &str) -> Option<Page> {
    let (site, path) = p.split_once(':')?;
    let site = match site {
        "c" => Site::CeeNaija,
        "a" => Site::AfricanGospelLyrics,
        _ => return None,
    };
    Some(Page { site, path: path.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "@Worship\tHarbour\nBoats at Dawn\t\t\nÌmọ́lẹ̀\tHarbour Youth\tc:harbour-imole/ a:2020/01/02/imole/ x:no/\n\n@Afro gospel\tAda River\nDawn\t\t\n";

    #[test]
    fn singers_and_their_songs_are_read() {
        let all = read(DATA);
        assert_eq!((all[0].name.as_str(), all[0].kind.as_str(), all[0].songs.len()), ("Harbour", "Worship", 2));
        let w = all[0].wanted(&all[0].songs[1]);
        assert_eq!((w.title.as_str(), w.singer.as_str(), w.pages.len()), ("Ìmọ́lẹ̀", "Harbour Youth", 2));
        assert_eq!(w.pages[1], Page { site: Site::AfricanGospelLyrics, path: "2020/01/02/imole/".into() });
        assert_eq!(all[1].wanted(&all[1].songs[0]).singer, "Ada River");
        // Typed without accents, and by the singer's name.
        assert!(all[0].songs[1].has(&fold("imole")) && all[0].is_named(&fold("harbour")));
    }

    #[test]
    fn the_list_that_ships_is_whole() {
        assert!(all().len() >= 40, "{}", all().len());
        for s in all() {
            assert!(!s.songs.is_empty(), "{} has no songs", s.name);
            let mut seen = std::collections::HashSet::new();
            for t in &s.songs {
                assert!(!t.folded.is_empty() && t.title.chars().count() <= 120, "{}: {}", s.name, t.title);
                assert!(seen.insert(&t.folded), "{}: {} is there twice", s.name, t.title);
            }
        }
        let first = search("sinach");
        assert_eq!(all()[first[0]].name, "Sinach");
    }
}
