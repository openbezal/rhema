//! Find online (SONG-121 – SONG-126). Nothing here changes Preview or Live.

use rhema_core::Millis;
use rhema_songs::model::Song;
use rhema_songs::online::{FindError, Found, TYPING_PAUSE};
use rhema_songs::parse::DEFAULT_LINES_PER_SLIDE;
use rune::{TextEdit, Tx};

use super::{Mode, SongRequest, ask, edit, may_leave};
use crate::AppState;

pub const FIND_KEY: &str = "find-online";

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

#[derive(Default)]
pub struct Find {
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

/// Enter, "Try again", or a pause in typing.
pub fn search_online(s: &mut AppState) {
    let Mode::Find(f) = &mut s.songs.mode else { return };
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
