//! Editing a song, or pasting a new one: the words on the left are the source of the slides.

use rhema_songs::model::{ArrangementId, Group, GroupId, HymnNumber, OccurrenceId, Song};
use rhema_songs::parse::{DEFAULT_LINES_PER_SLIDE, Parsed};
use rhema_songs::store::StoredSong;
use rune::{TextEdit, Tx};
use std::sync::Arc;

use super::{Mode, OpenSong, SongRequest, ask, focus, may_leave, show_song};
use crate::AppState;

pub const TITLE_KEY: &str = "song-title";
pub const WORDS_KEY: &str = "song-words";

pub struct Editor {
    /// The song as it would be saved now, but for the fields below.
    pub song: Song,
    pub revision: u64,
    pub title: TextEdit,
    pub words: TextEdit,
    pub author: TextEdit,
    pub singer: TextEdit,
    pub hymn: TextEdit,
    pub ccli: TextEdit,
    pub copyright: TextEdit,
    /// Lines that were left out as chords, web clutter and the like.
    pub cleaned: usize,
    pub saving: bool,
    /// "Discard your changes?" is shown.
    pub asking: bool,
    /// The words `song` was last made from.
    read: String,
    start: Song,
}

impl Editor {
    fn new(song: Song, revision: u64) -> Self {
        let c = &song.credits;
        let field = |t: Option<&String>| TextEdit::new(t.cloned().unwrap_or_default());
        Self {
            title: TextEdit::new(song.title.clone()),
            words: TextEdit::new(song.lyrics.clone()),
            author: TextEdit::new(c.authors.join(", ")),
            singer: field(c.singer.as_ref()),
            hymn: TextEdit::new(c.hymn.as_ref().map(HymnNumber::label).unwrap_or_default()),
            ccli: field(c.ccli_number.as_ref()),
            copyright: field(c.copyright.as_ref()),
            cleaned: 0,
            saving: false,
            asking: false,
            read: song.lyrics.clone(),
            start: song.clone(),
            song,
            revision,
        }
    }

    pub fn is_new(&self) -> bool {
        self.revision == 0
    }

    /// The song with the fields as typed.
    fn result(&self) -> Song {
        let mut song = self.song.clone();
        let typed = |t: &TextEdit| Some(t.text.trim().to_owned()).filter(|t| !t.is_empty());
        song.title = self.title.text.trim().to_owned();
        song.credits.authors = self.author.text.split(',').map(|a| a.trim().to_owned()).filter(|a| !a.is_empty()).collect();
        song.credits.singer = typed(&self.singer);
        song.credits.ccli_number = typed(&self.ccli);
        song.credits.copyright = typed(&self.copyright);
        let was = self.start.credits.hymn.as_ref();
        song.credits.hymn = match typed(&self.hymn) {
            Some(t) if was.is_some_and(|h| h.label() == t) => was.cloned(),
            Some(t) => Some(match t.rsplit_once(' ') {
                Some((book, n)) if n.starts_with(|c: char| c.is_ascii_digit()) => HymnNumber { book: Some(book.trim().to_owned()), number: n.to_owned() },
                _ => HymnNumber { book: None, number: t },
            }),
            None => None,
        };
        song
    }

    pub fn changed(&self) -> bool {
        self.result() != self.start || self.words.text != self.read
    }

    /// The order the song is sung in, with the arrangement being edited.
    pub fn order(&self) -> Vec<(OccurrenceId, &Group)> {
        let a = self.song.arrangement(self.arrangement());
        a.into_iter().flat_map(|a| &a.items).filter_map(|o| Some((o.id, self.song.group(o.group)?))).collect()
    }

    pub fn arrangement(&self) -> ArrangementId {
        self.song.default_arrangement()
    }

    pub fn lines(&self) -> u8 {
        self.song.lines_per_slide.unwrap_or(DEFAULT_LINES_PER_SLIDE)
    }

    fn read_words(&mut self) {
        self.read = self.words.text.clone();
        let parsed = self.song.set_lyrics(&self.read, DEFAULT_LINES_PER_SLIDE);
        self.cleaned = parsed.cleaned_up();
        let fill = |to: &mut TextEdit, from: Option<String>| {
            if let Some(from) = from.filter(|_| to.text.trim().is_empty()) {
                *to = TextEdit::new(from);
            }
        };
        fill(&mut self.title, parsed.title.clone());
        fill(&mut self.author, Some(self.song.credits.authors.join(", ")).filter(|a| !a.is_empty()));
        fill(&mut self.singer, self.song.credits.singer.clone());
        fill(&mut self.ccli, self.song.credits.ccli_number.clone());
        fill(&mut self.copyright, self.song.credits.copyright.clone());
    }
}

pub(super) fn poll(s: &mut AppState) -> bool {
    match &mut s.songs.mode {
        Mode::Edit(e) if e.words.text != e.read => {
            e.read_words();
            true
        }
        _ => false,
    }
}

/// "Paste words" and +: a new song with nothing in it.
pub fn paste_words(s: &mut AppState, tx: &mut Tx) {
    if may_leave(s) {
        begin(s, Song::new("", &Parsed::default()));
        tx.focus(WORDS_KEY, true);
    }
}

/// A new song to finish before saving it.
pub(super) fn begin(s: &mut AppState, song: Song) {
    s.songs.menu = None;
    let mut e = Editor::new(song, 0);
    // Nothing of it is saved, so leaving it is losing it.
    e.start = Song::new("", &Parsed::default());
    if e.words.text.is_empty() {
        e.start = e.song.clone();
    }
    s.songs.mode = Mode::Edit(Box::new(e));
}

/// Edit: the song Preview is in.
pub fn edit_open(s: &mut AppState) {
    if s.songs.editing().is_some() {
        return;
    }
    if let Some(o) = &s.songs.open {
        let (song, revision) = (o.stored.song.clone(), o.stored.revision);
        if o.saved {
            s.songs.menu = None;
            s.songs.mode = Mode::Edit(Box::new(Editor::new(song, revision)));
        } else {
            begin(s, song);
        }
        return;
    }
    let id = focus(s).and_then(|i| s.songs.items.get(i)).and_then(|i| i.song);
    match id.and_then(|id| s.songs.library.songs.get(&id)) {
        Some(st) => {
            let e = Editor::new(st.song.clone(), st.revision);
            s.songs.menu = None;
            s.songs.mode = Mode::Edit(Box::new(e));
        }
        None => s.toast("Pick a song first"),
    }
}

/// Cancel, and Show in the header. Changes are only thrown away when the operator says so.
pub fn cancel_edit(s: &mut AppState) {
    if let Mode::Edit(e) = &mut s.songs.mode {
        if e.changed() && !e.asking {
            e.asking = true;
        } else {
            s.songs.mode = Mode::Show;
        }
    }
}

pub fn save_edit(s: &mut AppState) {
    let Mode::Edit(e) = &mut s.songs.mode else { return };
    if e.saving {
        return;
    }
    if e.words.text != e.read {
        e.read_words();
    }
    let song = e.result();
    if song.slide_count() == 0 {
        s.toast("Type or paste the words first");
    } else if song.title.is_empty() {
        s.toast("Give the song a title");
    } else if let Err(why) = song.check() {
        s.toast(why.to_string());
    } else {
        e.saving = true;
        let revision = e.revision;
        ask(s, SongRequest::Save { song: Box::new(song), revision });
    }
}

/// "Show without saving" (SONG-39).
pub fn show_unsaved(s: &mut AppState) {
    let Mode::Edit(e) = &mut s.songs.mode else { return };
    if e.words.text != e.read {
        e.read_words();
    }
    let mut song = e.result();
    if song.slide_count() == 0 {
        s.toast("Type or paste the words first");
        return;
    }
    if song.title.is_empty() {
        let first = song.groups().first().and_then(|g| g.slides.first()).and_then(|s| s.lines.first());
        song.title = first.cloned().unwrap_or_default();
    }
    show_song(s, OpenSong { stored: Arc::new(StoredSong { song, revision: 0, saved_at: 0 }), arrangement: None, saved: false });
}

pub fn set_lines(s: &mut AppState, lines: u8) {
    if let Mode::Edit(e) = &mut s.songs.mode {
        e.song.lines_per_slide = Some(lines);
        e.read_words();
    }
}

pub fn add_part(s: &mut AppState, group: GroupId) {
    s.songs.menu = None;
    if let Mode::Edit(e) = &mut s.songs.mode {
        let a = e.arrangement();
        if let Err(why) = e.song.append_occurrence(a, group) {
            s.toast(why.to_string());
        }
    }
}

pub fn remove_part(s: &mut AppState, part: OccurrenceId) {
    if let Mode::Edit(e) = &mut s.songs.mode {
        let a = e.arrangement();
        if let Err(why) = e.song.remove_occurrence(a, part) {
            s.toast(why.to_string());
        }
    }
}
