//! The running order: the playlist, or one song opened by itself, as the slides Next walks through.

use std::sync::Arc;

use rhema_core::{CueKey, Input, SongCue};
use rhema_songs::model::{EntryId, EntryItem, Song, SongId};
use rhema_songs::parse::GroupKind;
use rhema_songs::run::{self, RunSlide, SlideKey};

use super::Library;
use crate::{AppState, apply};

/// One line of the Playlist panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub entry: EntryId,
    pub title: String,
    /// "Default · 12 slides".
    pub detail: String,
    pub hymn: Option<String>,
}

/// One song or text of the running order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub entry: Option<EntryId>,
    pub song: Option<SongId>,
    pub title: String,
    pub author: Option<String>,
    pub arrangement: Option<String>,
    /// Its slides in the running order.
    pub first: usize,
    pub len: usize,
    pub chips: Vec<Part>,
}

/// One "Jump to" chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub kind: Option<GroupKind>,
    /// Its slides in the running order.
    pub first: usize,
    pub len: usize,
}

fn cue_key(k: &SlideKey) -> CueKey {
    let part = |p: Option<String>| p.unwrap_or_default();
    CueKey(format!("{}|{}|{:?}", part(k.entry.map(|e| e.to_string())), part(k.song.map(|s| s.to_string())), k.place).into())
}

/// Whether the slide belongs to this playlist entry.
pub fn is_in(key: &CueKey, entry: EntryId) -> bool {
    key.0.split('|').next() == Some(entry.to_string().as_str())
}

pub(super) fn song_of(key: &CueKey) -> Option<SongId> {
    key.0.split('|').nth(1)?.parse().ok()
}

pub(crate) fn first_line(words: &str) -> String {
    words.lines().next().unwrap_or_default().to_owned()
}

fn rows(l: &Library, slides: &[RunSlide]) -> Vec<Row> {
    let Some(p) = &l.playlist else { return Vec::new() };
    p.entries
        .iter()
        .map(|e| {
            let n = slides.iter().filter(|s| s.key.entry == Some(e.id)).count();
            let slides = format!("{n} {}", if n == 1 { "slide" } else { "slides" });
            match &e.item {
                EntryItem::Song { song, arrangement, .. } => {
                    let song = l.songs.get(song).map(|s| &s.song);
                    let name = song.and_then(|s| s.arrangement_or_default(Some(*arrangement))).map(|a| a.name.clone()).unwrap_or_default();
                    Row {
                        entry: e.id,
                        title: song.map(|s| s.title.clone()).unwrap_or_default(),
                        detail: format!("{name} · {slides}"),
                        hymn: song.and_then(|s| s.credits.hymn.as_ref()).map(|h| h.label()),
                    }
                }
                EntryItem::Text(t) => Row { entry: e.id, title: first_line(&t.words), detail: format!("Text · {slides}"), hymn: None },
            }
        })
        .collect()
}

/// Makes the running order again and gives it to `Core`. Preview goes to the slide at `start`, or
/// stays with the words it was on.
pub(super) fn rebuild(s: &mut AppState, start: Option<usize>) {
    let u = &mut s.songs;
    let l = &u.library;
    let all = l.playlist.as_ref().map(|p| run::run_playlist(p, |id| l.songs.get(&id).map(|s| &s.song))).unwrap_or_default();
    u.rows = rows(l, &all);
    let new = match (&u.text, &u.open) {
        (Some((id, text)), _) => run::run_text(*id, text),
        (_, Some(o)) => run::run_song(&o.stored.song, o.arrangement),
        _ => all,
    };
    let find = |id: SongId| -> Option<&Song> {
        let open = u.open.as_ref().map(|o| &o.stored.song).filter(|o| o.id == id);
        open.or_else(|| l.songs.get(&id).map(|s| &s.song))
    };
    let was = s.core.songs.preview.as_ref().and_then(|k| u.run.iter().find(|r| cue_key(&r.key) == *k)).map(|r| r.key);
    let preview = match start {
        Some(i) => new.get(i).map(|r| r.key),
        None => was.and_then(|k| run::follow(&u.run, k, &new)),
    };

    let mut items: Vec<Item> = Vec::new();
    let mut cues: Vec<SongCue> = Vec::with_capacity(new.len());
    let mut title: Arc<str> = "".into();
    for (at, r) in new.iter().enumerate() {
        if r.number == 1 {
            let song = r.key.song.and_then(find);
            title = song.map_or_else(|| first_line(&r.words), |s| s.title.clone()).into();
            items.push(Item {
                entry: r.key.entry,
                song: r.key.song,
                title: title.to_string(),
                author: song.and_then(|s| s.credits.authors.first().cloned()),
                arrangement: song.and_then(|s| s.arrangement_or_default(r.arrangement)).map(|a| a.name.clone()),
                first: at,
                len: r.total,
                chips: chips(new.get(at..at + r.total).unwrap_or_default(), at),
            });
        }
        let Some(item) = items.last() else { continue };
        let chip = item.chips.iter().position(|c| (c.first..c.first + c.len).contains(&at)).map_or(0, |i| i + 1);
        cues.push(SongCue {
            key: cue_key(&r.key),
            item: (items.len() - 1) as u32,
            chip: small(chip),
            title: title.clone(),
            group: r.group.as_str().into(),
            words: r.words.as_str().into(),
            caption: r.caption.as_deref().map(Into::into),
            number: small(r.number),
            total: small(r.total),
            sung: r.kind.is_some_and(|k| !k.is_display()),
        });
    }
    u.items = items;
    u.run = new;
    if start.is_some() {
        u.reveal = preview.map(|k| super::card_key(&cue_key(&k)));
    }
    apply(s, Input::SongRun { run: cues.into(), preview: preview.map(|k| cue_key(&k)) });
}

fn chips(item: &[RunSlide], from: usize) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for c in run::chips(item) {
        let first = from + item.iter().position(|s| s.key == c.key).unwrap_or(0);
        if let Some(last) = out.last_mut() {
            last.len = first - last.first;
        }
        out.push(Part { name: c.name, kind: c.kind, first, len: 0 });
    }
    if let Some(last) = out.last_mut() {
        last.len = from + item.len() - last.first;
    }
    out
}

fn small(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}
