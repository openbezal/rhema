//! The running order: arrangements and playlists as the slides Next walks through (SONG-42,
//! SONG-44, SONG-57, SONG-77).

use crate::model::{
    ArrangementId, EntryId, EntryItem, Occurrence, OccurrenceId, Playlist, QuickText, SlideId,
    Song, SongId,
};
use crate::parse::GroupKind;

/// Where a slide sits. Stable while the song and playlist are edited: it names the playlist entry,
/// the occurrence and the slide, never a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlideKey {
    /// `None` for a song opened on its own.
    pub entry: Option<EntryId>,
    pub song: Option<SongId>,
    pub place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Slide {
        occurrence: OccurrenceId,
        slide: SlideId,
    },
    /// The slide without words that ends every song.
    Blank,
    /// A quick text.
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSlide {
    pub key: SlideKey,
    pub arrangement: Option<ArrangementId>,
    /// "Verse 1", "Blank" or "Text".
    pub group: String,
    /// `None` for Blank and Text.
    pub kind: Option<GroupKind>,
    /// Lines joined with `\n`. Empty on Blank.
    pub words: String,
    pub caption: Option<String>,
    /// The most specific theme set: slide, entry, song. `None` means "Theme for all songs".
    pub theme: Option<String>,
    /// 1-based position in the entry, and how many slides it has with its Blank.
    pub number: usize,
    pub total: usize,
}

/// One "Jump to" chip (SONG-57).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub name: String,
    pub kind: Option<GroupKind>,
    /// The occurrence's first slide.
    pub key: SlideKey,
}

/// What a playlist entry adds to its song.
#[derive(Clone, Copy, Debug, Default)]
struct EntryView<'a> {
    id: Option<EntryId>,
    theme: Option<&'a String>,
}

fn expand(song: &Song, arrangement: Option<ArrangementId>, entry: EntryView<'_>) -> Vec<RunSlide> {
    let arrangement = song.arrangement_or_default(arrangement);
    let key = |place| SlideKey {
        entry: entry.id,
        song: Some(song.id),
        place,
    };
    let song_theme = entry.theme.or(song.theme.as_ref());
    let items = arrangement.map_or(&[][..], |a| &a.items);
    let mut out = Vec::new();
    for Occurrence { id, group } in items {
        let Some(g) = song.group(*group) else {
            continue;
        };
        for s in &g.slides {
            out.push(RunSlide {
                key: key(Place::Slide {
                    occurrence: *id,
                    slide: s.id,
                }),
                arrangement: arrangement.map(|a| a.id),
                group: g.name.clone(),
                kind: Some(g.kind),
                words: s.lines.join("\n"),
                caption: s.caption.clone().or_else(|| song.caption.clone()),
                theme: s.theme.as_ref().or(song_theme).cloned(),
                number: 0,
                total: 0,
            });
        }
    }
    out.push(RunSlide {
        key: key(Place::Blank),
        arrangement: arrangement.map(|a| a.id),
        group: "Blank".into(),
        kind: None,
        words: String::new(),
        caption: None,
        theme: song_theme.cloned(),
        number: 0,
        total: 0,
    });
    let total = out.len();
    for (s, n) in out.iter_mut().zip(1..) {
        s.number = n;
        s.total = total;
    }
    out
}

/// A song opened on its own, ending in Blank.
pub fn run_song(song: &Song, arrangement: Option<ArrangementId>) -> Vec<RunSlide> {
    expand(song, arrangement, EntryView::default())
}

/// A whole playlist in order. `find` returns each song's latest saved revision (SONG-113); an entry
/// whose song it does not know is skipped.
pub fn run_playlist<'a>(
    playlist: &Playlist,
    mut find: impl FnMut(SongId) -> Option<&'a Song>,
) -> Vec<RunSlide> {
    let mut out = Vec::new();
    for e in &playlist.entries {
        match &e.item {
            EntryItem::Song {
                song, arrangement, ..
            } => {
                if let Some(song) = find(*song) {
                    let view = EntryView {
                        id: Some(e.id),
                        theme: e.theme.as_ref(),
                    };
                    out.extend(expand(song, Some(*arrangement), view));
                }
            }
            EntryItem::Text(t) => out.extend(run_text(e.id, t).into_iter().map(|s| RunSlide {
                theme: e.theme.clone(),
                ..s
            })),
        }
    }
    out
}

/// A quick text as its one slide.
pub fn run_text(entry: EntryId, text: &QuickText) -> Vec<RunSlide> {
    vec![RunSlide {
        key: SlideKey {
            entry: Some(entry),
            song: None,
            place: Place::Text,
        },
        arrangement: None,
        group: "Text".into(),
        kind: None,
        words: text.words.clone(),
        caption: text.caption.clone(),
        theme: None,
        number: 1,
        total: 1,
    }]
}

/// The chips of one entry's slides, its Blank last.
pub fn chips(run: &[RunSlide]) -> Vec<Chip> {
    let mut out: Vec<Chip> = Vec::new();
    let mut last: Option<(Option<EntryId>, OccurrenceId)> = None;
    for s in run {
        let at = match s.key.place {
            Place::Slide { occurrence, .. } => Some((s.key.entry, occurrence)),
            _ => None,
        };
        if at.is_none() || at != last {
            out.push(Chip {
                name: s.group.clone(),
                kind: s.kind,
                key: s.key,
            });
        }
        last = at;
    }
    out
}

/// Where Preview goes when a song is saved or its arrangement is switched (SONG-35, SONG-44): the
/// same slide if it is still there, else the same words nearest to the old place, else the first
/// slide of the same group, else the first slide of the entry.
pub fn follow(old: &[RunSlide], key: SlideKey, new: &[RunSlide]) -> Option<SlideKey> {
    if new.iter().any(|s| s.key == key) {
        return Some(key);
    }
    let at = old.iter().position(|s| s.key == key);
    let mine = |s: &&RunSlide| s.key.entry == key.entry && s.key.song == key.song;
    let was = at.and_then(|i| old.get(i));
    let same_words = was.and_then(|w| {
        new.iter()
            .filter(mine)
            .filter(|s| s.words == w.words && s.kind.is_some() == w.kind.is_some())
            .min_by_key(|s| s.number.abs_diff(w.number))
    });
    let same_group = || was.and_then(|w| new.iter().filter(mine).find(|s| s.group == w.group));
    same_words
        .or_else(same_group)
        .or_else(|| new.iter().find(mine))
        .map(|s| s.key)
}
