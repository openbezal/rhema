//! Find online (SONG-121 – SONG-126). Nothing here changes Preview or Live.

use rhema_core::Millis;
use rhema_songs::model::Song;
use rhema_songs::fold::fold;
use rhema_songs::online::{FindError, Found, TYPING_PAUSE, Wanted};
use rhema_songs::parse::{DEFAULT_LINES_PER_SLIDE, Parsed};
use rhema_songs::singers::{self, Singer, Title};
use rune::{TextEdit, Tx};

use super::{Mode, SongRequest, ask, edit, may_leave};
use crate::AppState;

pub const FIND_KEY: &str = "find-online";
pub const SINGER_KEY: &str = "find-singer";
/// Titles listed at first, and how many more each "Show more" brings.
const LISTED: usize = 200;

#[derive(Default)]
pub enum FindState {
    #[default]
    Empty,
    Searching,
    Done(Vec<Hit>),
    Failed(FindError),
}

/// A result, with its words read into a song once.
pub struct Hit {
    pub found: Found,
    pub song: Song,
}

/// "By singer" (SONG-139): pick a singer, then a song, and its words are looked for.
pub struct Singers {
    pub filter: TextEdit,
    /// Position in `singers::GENRES`; `None` = every genre.
    pub genre: Option<usize>,
    /// Only names under this letter.
    pub letter: Option<char>,
    /// Position in `singers::all()`.
    pub singer: usize,
    pub listed: usize,
    /// The song whose words are being shown.
    pub wanted: Option<Wanted>,
    /// What the filter was when `shown` was made.
    filtered: String,
    shown: Vec<usize>,
}

impl Default for Singers {
    fn default() -> Self {
        Self { filter: TextEdit::default(), genre: None, letter: None, singer: 0, listed: LISTED, wanted: None, filtered: String::new(), shown: (0..singers::all().len()).collect() }
    }
}

impl Singers {
    pub fn shown(&self) -> impl Iterator<Item = (usize, &'static Singer)> {
        self.shown.iter().filter_map(|&i| Some((i, singers::all().get(i)?)))
    }

    fn in_genre(&self, s: &Singer) -> bool {
        self.genre.is_none_or(|g| s.is_genre(g))
    }

    /// Whether the genre picked has a name under this letter.
    pub fn has_letter(&self, letter: char) -> bool {
        singers::all().iter().any(|s| s.letter() == letter && self.in_genre(s))
    }

    /// Works out the list again, and keeps the singer picked if still in it.
    fn narrow(&mut self) {
        let found = if self.filtered.is_empty() { (0..singers::all().len()).collect() } else { singers::search(&self.filtered) };
        let keep = |i: &usize| singers::all().get(*i).is_some_and(|s| self.in_genre(s) && self.letter.is_none_or(|l| s.letter() == l));
        self.shown = found.into_iter().filter(keep).collect();
        self.listed = LISTED;
        if self.singer().is_none() {
            self.singer = self.shown.first().copied().unwrap_or(0);
        }
    }

    /// The singer picked, unless the filter leaves them out.
    pub fn singer(&self) -> Option<&'static Singer> {
        self.shown().find(|(i, _)| *i == self.singer).map(|(_, s)| s)
    }

    pub fn songs(&self) -> Vec<&'static Title> {
        let want = fold(&self.filtered);
        self.singer().map(|s| s.songs.iter().filter(|t| s.is_named(&want) || t.has(&want)).collect()).unwrap_or_default()
    }
}

#[derive(Default)]
pub struct Find {
    /// `Some` while looking by singer.
    pub singers: Option<Singers>,
    pub search: TextEdit,
    pub state: FindState,
    pub chosen: usize,
    /// What was last asked for.
    asked: String,
    /// The text at the last keystroke, and when that was.
    typed: (String, Millis),
}

impl Find {
    pub fn chosen(&self) -> Option<&Hit> {
        match &self.state {
            FindState::Done(hits) => hits.get(self.chosen),
            _ => None,
        }
    }
}

pub fn open_find(s: &mut AppState, tx: &mut Tx) {
    if may_leave(s) {
        s.songs.menu = None;
        // What was not found in the library is what to look for.
        let search = TextEdit::new(s.songs.search.text.trim());
        s.songs.mode = Mode::Find(Box::new(Find { search, ..Find::default() }));
        tx.focus(FIND_KEY, true);
    }
}

pub fn close_find(s: &mut AppState) {
    ask(s, SongRequest::StopFinding);
    s.songs.mode = Mode::Show;
}

/// 0 is by name, 1 is by singer. Nothing found the other way stays on screen.
pub fn find_by(s: &mut AppState, way: usize) {
    let Mode::Find(f) = &mut s.songs.mode else { return };
    if f.singers.is_some() == (way == 1) {
        return;
    }
    f.singers = (way == 1).then(Singers::default);
    f.state = FindState::Empty;
    f.asked.clone_from(&f.search.text.trim().to_owned());
    ask(s, SongRequest::StopFinding);
}

pub fn pick_singer(s: &mut AppState, at: usize) {
    if let Some(b) = by_singer(s) {
        (b.singer, b.listed) = (at, LISTED);
    }
}

pub fn pick_genre(s: &mut AppState, genre: Option<usize>) {
    if let Some(b) = by_singer(s) {
        b.genre = genre;
        if b.letter.is_some_and(|l| !b.has_letter(l)) {
            b.letter = None;
        }
        b.narrow();
    }
}

/// A second press shows every letter again.
pub fn pick_letter(s: &mut AppState, letter: char) {
    if let Some(b) = by_singer(s) {
        b.letter = (b.letter != Some(letter)).then_some(letter);
        b.narrow();
    }
}

pub fn more_titles(s: &mut AppState) {
    if let Some(b) = by_singer(s) {
        b.listed += 2 * LISTED;
    }
}

/// Looks for the words of one song.
pub fn pick_title(s: &mut AppState, title: &'static Title) {
    let Some(b) = by_singer(s) else { return };
    let Some(singer) = b.singer() else { return };
    b.wanted = Some(singer.wanted(title));
    look_up(s);
}

fn look_up(s: &mut AppState) {
    let Mode::Find(f) = &mut s.songs.mode else { return };
    let Some(w) = f.singers.as_ref().and_then(|b| b.wanted.clone()) else { return };
    f.state = FindState::Searching;
    ask(s, SongRequest::FindSong(w));
}

/// Back to the singer's songs.
pub fn back_to_singer(s: &mut AppState) {
    let Mode::Find(f) = &mut s.songs.mode else { return };
    f.state = FindState::Empty;
    if let Some(b) = &mut f.singers {
        b.wanted = None;
    }
    ask(s, SongRequest::StopFinding);
}

/// Nobody had the words: a new song with its title and singer filled in, ready for them.
pub fn paste_for_singer(s: &mut AppState, tx: &mut Tx) {
    let Some(w) = by_singer(s).and_then(|b| b.wanted.clone()) else { return };
    let mut song = Song::new(&w.title, &Parsed::default());
    song.credits.singer = Some(w.singer);
    edit::begin(s, song);
    tx.focus(super::WORDS_KEY, true);
}

fn by_singer(s: &mut AppState) -> Option<&mut Singers> {
    match &mut s.songs.mode {
        Mode::Find(f) => f.singers.as_mut(),
        _ => None,
    }
}

/// Enter, "Try again", or a pause in typing.
pub fn search_online(s: &mut AppState) {
    let Mode::Find(f) = &mut s.songs.mode else { return };
    if f.singers.is_some() {
        return look_up(s);
    }
    let words = f.search.text.trim().to_owned();
    f.asked.clone_from(&words);
    if words.is_empty() {
        f.state = FindState::Empty;
        ask(s, SongRequest::StopFinding);
    } else {
        f.state = FindState::Searching;
        ask(s, SongRequest::Find(words));
    }
}

pub(super) fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    let now = s.now;
    let Mode::Find(f) = &mut s.songs.mode else { return false };
    if let Some(b) = &mut f.singers {
        let text = b.filter.text.trim();
        if text == b.filtered {
            return false;
        }
        b.filtered = text.to_owned();
        // What is typed is looked for under every letter.
        b.letter = None;
        b.narrow();
        return true;
    }
    let text = f.search.text.trim();
    if text == f.asked || (f.asked.is_empty() && matches!(f.state, FindState::Searching)) {
        return false;
    }
    if f.typed.0 != text {
        f.typed = (text.to_owned(), now);
    }
    let due = f.typed.1.plus(TYPING_PAUSE.as_millis() as u64);
    if now < due {
        tx.wake_after(std::time::Duration::from_millis(due.0 - now.0));
        return false;
    }
    search_online(s);
    true
}

pub(super) fn found(s: &mut AppState, r: Result<Vec<Found>, FindError>) {
    let Mode::Find(f) = &mut s.songs.mode else { return };
    f.chosen = 0;
    f.state = match r {
        // A newer search is on its way.
        Err(FindError::Cancelled) => return,
        Err(e) => FindState::Failed(e),
        Ok(all) => FindState::Done(
            all.into_iter()
                .map(|found| {
                    let song = found.into_song(&found.draft(DEFAULT_LINES_PER_SLIDE));
                    Hit { found, song }
                })
                .collect(),
        ),
    };
}

fn take(s: &AppState) -> Option<Song> {
    match &s.songs.mode {
        Mode::Find(f) => f.chosen().map(|h| h.song.clone()),
        _ => None,
    }
}

pub fn edit_found(s: &mut AppState) {
    if let Some(song) = take(s) {
        edit::begin(s, song);
    }
}

pub fn add_found(s: &mut AppState) {
    if let Some(song) = take(s) {
        ask(s, SongRequest::Save { song: Box::new(song), revision: 0 });
    }
}
