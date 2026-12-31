//! The Songs desk: what is open, the running order it makes, and what the operator does with it.
//!
//! The library lives on a thread of its own in `rhema-app`. The desk sends it a [`SongRequest`] and
//! is told what happened by a [`SongEvent`]; after every change it gets a whole new [`Library`].

mod edit;
mod find;
mod following;
mod hymnals;
mod import;
mod leaving;
mod quick;
mod running;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use rhema_core::{Action, CueKey, Desk, Input, LiveContent, OperatorVia, Outcome};
use rhema_songs::exchange::Book;
use rhema_songs::hymnals::Have;
use rhema_songs::model::{ArrangementId, EntryId, LibraryId, Playlist, PlaylistId, PlaylistInfo, QuickText, Song, SongId, Template, TemplateId};
use rhema_songs::online::{FindError, Found, Wanted};
use rhema_songs::run::RunSlide;
use rhema_songs::search::{PAGE, Page, Query, SearchIndex, Shelf};
use rhema_songs::store::{Choice, StoredSong};
use rune::{TextEdit, Tx};

use crate::themes::Then;
use crate::{AppState, Product, apply, dispatch};

pub use edit::{Editor, TITLE_KEY, WORDS_KEY, add_part, cancel_edit, edit_open, paste_words, remove_part, save_edit, set_lines, show_unsaved};
pub use find::{FIND_KEY, Find, FindState, Hit, SINGER_KEY, Singers, add_found, back_to_singer, close_find, edit_found, find_by, more_titles, open_find, paste_for_singer, pick_genre, pick_letter, pick_singer, pick_title, search_online};
pub use following::{Follow, heard, state as following};
pub use hymnals::{Pulled, open_book, pull, show_shelf, shows_books};
pub use import::{Ask, BOOK_KEY, answer, choose_files, open_import, name_book};
pub use leaving::{close_without_saving, dismiss, save_and_close};
pub(crate) use leaving::may_close;
pub use quick::{Quick, TEXT_KEY, add_quick, forget_template, keep_template, open_quick, preview_quick, use_template};
pub use running::{Item, Row, is_in};
pub(crate) use running::first_line;

pub const SEARCH_KEY: &str = "song-search";
pub const GRID_KEY: &str = "song-grid";

/// What the desk asks the song library to do.
#[derive(Clone, Debug)]
pub enum SongRequest {
    Open(SongId),
    /// `revision` 0 is a new song.
    Save { song: Box<Song>, revision: u64 },
    Delete { song: SongId, on_air: Option<SongId> },
    ShowPlaylist(PlaylistId),
    NewPlaylist(String),
    RenamePlaylist(PlaylistId, String),
    DeletePlaylist(PlaylistId),
    /// To the playlist shown; one is made if there is none.
    AddSong(SongId, Option<ArrangementId>),
    AddText(QuickText),
    /// A quick text to use again, and its name.
    KeepTemplate(String, QuickText),
    ForgetTemplate(TemplateId),
    RemoveEntry(EntryId),
    UndoRemove,
    MoveEntry(EntryId, usize),
    SetArrangement(EntryId, ArrangementId),
    Import { paths: Vec<PathBuf>, book: Option<Book>, same: Option<Choice> },
    /// The latest version of every hymnal Rhema provides.
    PullHymnals,
    Find(String),
    /// One song picked from a singer's list.
    FindSong(Wanted),
    StopFinding,
}

/// The library as the desk shows it.
#[derive(Clone, Debug, Default)]
pub struct Library {
    pub index: Arc<SearchIndex>,
    pub playlists: Vec<PlaylistInfo>,
    pub playlist: Option<Playlist>,
    /// The songs of `playlist`.
    pub songs: HashMap<SongId, Arc<StoredSong>>,
    /// Quick texts to start from.
    pub templates: Vec<Template>,
    /// The hymnals, by name.
    pub books: Vec<rhema_songs::model::Library>,
    /// The version Rhema provided last.
    pub hymnals: Option<Have>,
}

#[derive(Clone, Debug)]
pub enum SongEvent {
    Library(Library),
    /// The library can't be opened; nothing is saved.
    Unavailable(String),
    Opened(Arc<StoredSong>),
    Saved(Arc<StoredSong>),
    Deleted { song: SongId, title: String },
    Added { title: String },
    Removed { title: String },
    /// These files are hymns: the book needs a name and a code.
    NeedsBook(Vec<PathBuf>),
    /// Some songs are in the library already.
    NeedsAnswer { paths: Vec<PathBuf>, book: Option<Book>, same: usize, total: usize },
    Imported { summary: String, skipped: Vec<String>, only: Option<SongId> },
    Hymnals(Result<Pulled, String>),
    Found(Result<Vec<Found>, FindError>),
    /// Something was refused, in words for the operator. An open editor keeps its text.
    Failed(String),
}

/// A song opened by itself, outside the playlist.
#[derive(Clone, Debug)]
pub struct OpenSong {
    pub stored: Arc<StoredSong>,
    pub arrangement: Option<ArrangementId>,
    /// False for words shown without saving them (SONG-39).
    pub saved: bool,
}

#[derive(Default)]
pub enum Mode {
    #[default]
    Show,
    Edit(Box<Editor>),
    Find(Box<Find>),
    /// Quick text.
    Text,
}

/// The name being typed for a playlist.
pub struct Naming {
    /// `None` makes a new one.
    pub id: Option<PlaylistId>,
    pub edit: TextEdit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Playlists,
    Arrangements,
    Parts,
}

/// What the list was last made for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Searched {
    text: String,
    shelf: Shelf,
    book: Option<LibraryId>,
    listed: usize,
}

#[derive(Default)]
pub struct SongsUi {
    pub library: Library,
    /// The first [`SongEvent::Library`] has come.
    pub loaded: bool,
    pub problem: Option<String>,
    /// `None` shows the playlist.
    pub open: Option<OpenSong>,
    /// A quick text shown by itself. Never at the same time as `open`.
    pub text: Option<(EntryId, QuickText)>,
    pub quick: Quick,
    /// Rhema closes once the song in the editor is saved.
    closing: Option<Then>,
    pub mode: Mode,
    pub menu: Option<Menu>,
    pub naming: Option<Naming>,
    pub ask: Option<Ask>,
    pub search: TextEdit,
    /// Songs or Hymnals.
    pub shelf: Shelf,
    /// The hymnal opened from the list of books.
    pub book: Option<LibraryId>,
    /// The hymnals are on their way.
    pub pulling: bool,
    pub page: Page,
    /// How many results are listed.
    pub listed: usize,
    searched: Option<Searched>,
    /// The playlist's rows, and the songs and texts of the running order.
    pub rows: Vec<Row>,
    pub items: Vec<Item>,
    /// Slide for slide the same as `Core::songs.run`.
    pub run: Vec<RunSlide>,
    /// A card to scroll to.
    pub(crate) reveal: Option<String>,
    seen_live: Option<CueKey>,
    following: Option<following::Following>,
    /// Where typing goes when its field has just gone away.
    pub(crate) spare: TextEdit,
}

impl SongsUi {
    pub fn total(&self) -> usize {
        self.library.index.len()
    }

    /// Songs is where the list starts.
    pub fn shelf(&self) -> Shelf {
        if self.shelf == Shelf::Hymnals { Shelf::Hymnals } else { Shelf::Songs }
    }

    pub fn editing(&self) -> Option<&Editor> {
        match &self.mode {
            Mode::Edit(e) => Some(e),
            _ => None,
        }
    }

    /// Something is open that keeps the desk's single keys to itself.
    pub fn is_asking(&self) -> bool {
        self.menu.is_some() || self.naming.is_some() || self.ask.is_some()
    }
}

pub(crate) fn ask(s: &mut AppState, req: SongRequest) {
    s.services.effects.songs(req);
}

/// The slide on screen, if a song is.
pub fn live_key(s: &AppState) -> Option<&CueKey> {
    match &s.core.live.content {
        LiveContent::Song(cue) => Some(&cue.key),
        _ => None,
    }
}

/// Whether people can see a song slide now: it is live, and not Cleared, Black or off air.
pub fn is_showing(s: &AppState) -> bool {
    s.core.on_air && !s.core.black && s.core.live_song().is_some()
}

/// Whether slide `at` is of the song people can see now.
fn is_of_song_showing(s: &AppState, at: usize) -> bool {
    let run = &s.core.songs.run;
    let (Some(live), Some(cue)) = (live_key(s).filter(|_| is_showing(s)), run.get(at)) else { return false };
    match run.iter().find(|c| c.key == *live) {
        Some(l) => l.item == cue.item,
        // The song on screen was opened another way since.
        None => running::song_of(live).is_some_and(|id| running::song_of(&cue.key) == Some(id)),
    }
}

/// Whether Preview has something to say: not while it would only repeat the slide on screen.
pub fn wants_preview(s: &AppState) -> bool {
    !is_showing(s) || s.core.songs.preview.as_ref().is_some_and(|k| live_key(s) != Some(k))
}

/// The song or text the operator is working on: the one Preview is in.
pub fn focus(s: &AppState) -> Option<usize> {
    let item = s.core.songs.preview_cue()?.item as usize;
    (item < s.songs.items.len()).then_some(item)
}

/// Bring `Core` in line with the page the operator is looking at.
pub fn show_desk(s: &mut AppState) {
    let desk = if s.ui.product == Product::Songs { Desk::Songs } else { Desk::Bible };
    if s.core.desk != desk {
        apply(s, Input::DeskShown(desk));
    }
}

pub fn receive(s: &mut AppState, ev: SongEvent) {
    match ev {
        SongEvent::Library(l) => {
            s.songs.library = l;
            s.songs.loaded = true;
            s.songs.problem = None;
            s.songs.searched = None;
            if s.songs.book.is_some_and(|b| !s.songs.library.books.iter().any(|l| l.id == b)) {
                s.songs.book = None;
            }
            running::rebuild(s, None);
        }
        SongEvent::Unavailable(why) => {
            s.songs.loaded = true;
            s.songs.problem = Some(why);
        }
        SongEvent::Opened(stored) => show_song(s, OpenSong { stored, arrangement: None, saved: true }),
        SongEvent::Saved(stored) => {
            let in_playlist = s.songs.open.is_none() && s.songs.text.is_none() && s.songs.library.songs.contains_key(&stored.song.id);
            s.songs.mode = Mode::Show;
            s.toast(format!("Saved \u{201c}{}\u{201d}", stored.song.title));
            // A song saved from the playlist stays there; `Library` follows with its new words.
            if !in_playlist {
                let arrangement = s.songs.open.as_ref().filter(|o| o.stored.song.id == stored.song.id).and_then(|o| o.arrangement);
                s.songs.open = Some(OpenSong { stored, arrangement, saved: true });
                s.songs.text = None;
                running::rebuild(s, None);
            }
        }
        SongEvent::Deleted { song, title } => {
            if s.songs.open.as_ref().is_some_and(|o| o.stored.song.id == song) {
                s.songs.open = None;
            }
            // Another song may be in the editor, with changes not saved yet.
            if s.songs.editing().is_some_and(|e| e.song.id == song) {
                s.songs.mode = Mode::Show;
            }
            running::rebuild(s, None);
            s.toast(format!("Deleted \u{201c}{title}\u{201d}"));
        }
        SongEvent::Added { title } => s.toast(format!("Added \u{201c}{title}\u{201d} to the playlist")),
        SongEvent::Removed { title } => {
            s.toast(format!("Removed \u{201c}{title}\u{201d}"));
            if let Some(t) = &mut s.ui.toast {
                t.until = s.now.plus(8_000);
                t.undo_song = true;
            }
        }
        SongEvent::NeedsBook(paths) => import::ask_book(s, paths),
        SongEvent::NeedsAnswer { paths, book, same, total } => s.songs.ask = Some(Ask::Same { paths, book, same, total }),
        SongEvent::Imported { summary, skipped, only } => {
            if let Some(id) = only {
                ask(s, SongRequest::Open(id));
            }
            if skipped.is_empty() {
                s.toast(summary);
            } else {
                s.songs.ask = Some(Ask::Skipped { summary, lines: skipped });
            }
        }
        SongEvent::Hymnals(r) => hymnals::pulled(s, r),
        SongEvent::Found(r) => find::found(s, r),
        SongEvent::Failed(why) => {
            if let Mode::Edit(e) = &mut s.songs.mode {
                e.saving = false;
            }
            s.toast(why);
        }
    }
}

fn show_song(s: &mut AppState, open: OpenSong) {
    s.songs.open = Some(open);
    s.songs.text = None;
    s.songs.menu = None;
    s.songs.mode = Mode::Show;
    running::rebuild(s, Some(0));
}

/// False, with the question asked, when changes in the editor would be lost.
pub(crate) fn may_leave(s: &mut AppState) -> bool {
    match &mut s.songs.mode {
        Mode::Edit(e) if e.changed() => {
            e.asking = true;
            s.toast("Save or discard your changes first");
            false
        }
        _ => true,
    }
}

/// A click in the Songs list. It never puts anything on screen (SONG-12).
pub fn open(s: &mut AppState, id: SongId) {
    if may_leave(s) {
        ask(s, SongRequest::Open(id));
    }
}

/// A click on a playlist row: its song, with its first slide in Preview.
pub fn pick_row(s: &mut AppState, entry: EntryId) -> bool {
    if !may_leave(s) {
        return false;
    }
    s.songs.mode = Mode::Show;
    s.songs.menu = None;
    if s.songs.open.take().is_some() | s.songs.text.take().is_some() {
        running::rebuild(s, None);
    }
    let Some(first) = s.songs.items.iter().find(|i| i.entry == Some(entry)).map(|i| i.first) else { return false };
    preview_at(s, first);
    true
}

pub fn present_row(s: &mut AppState, entry: EntryId) {
    if pick_row(s, entry) {
        dispatch(s, Action::PresentPreview, OperatorVia::Ui);
    }
}

fn preview_at(s: &mut AppState, at: usize) {
    if let Some(key) = s.core.songs.run.get(at).map(|c| c.key.clone()) {
        reveal(s, &key);
        dispatch(s, Action::SongPreview(key), OperatorVia::Ui);
    }
}

/// A click on a slide. In the song on screen it goes on screen; in any other it goes to Preview,
/// unless One-click live is on (SONG-65).
pub fn pick(s: &mut AppState, at: usize) {
    let Some(key) = s.core.songs.run.get(at).map(|c| c.key.clone()) else { return };
    let action = if s.ui.one_click_live || is_of_song_showing(s, at) { Action::SongPresent(key) } else { Action::SongPreview(key) };
    dispatch(s, action, OperatorVia::Ui);
}

pub fn present(s: &mut AppState, at: usize) {
    if let Some(key) = s.core.songs.run.get(at).map(|c| c.key.clone()) {
        dispatch(s, Action::SongPresent(key), OperatorVia::Ui);
    }
}

/// A click on a "Jump to" chip: the same as its slide, which is scrolled to.
pub fn jump(s: &mut AppState, at: usize) {
    if let Some(key) = s.core.songs.run.get(at).map(|c| c.key.clone()) {
        reveal(s, &key);
    }
    pick(s, at);
}

/// A click on a slide of "Next": it follows the one on screen, so it goes on screen as well, even
/// when it is the next song's.
pub fn pick_next(s: &mut AppState, at: usize) {
    if !is_showing(s) {
        return jump(s, at);
    }
    if let Some(key) = s.core.songs.run.get(at).map(|c| c.key.clone()) {
        reveal(s, &key);
    }
    present(s, at);
}

/// ↑ and ↓.
pub fn step_preview(s: &mut AppState, forward: bool) {
    let run = &s.core.songs.run;
    let Some(at) = s.core.songs.preview.as_ref().and_then(|k| run.iter().position(|c| c.key == *k)) else { return };
    let to = if forward { (at + 1).min(run.len() - 1) } else { at.saturating_sub(1) };
    if to != at {
        preview_at(s, to);
    }
}

/// Q and the + on a result.
pub fn add_to_playlist(s: &mut AppState, id: SongId) {
    let arrangement = s.songs.open.as_ref().filter(|o| o.stored.song.id == id).and_then(|o| o.arrangement);
    ask(s, SongRequest::AddSong(id, arrangement));
}

/// Q: the song opened by itself.
pub fn add_open(s: &mut AppState) {
    match &s.songs.open {
        Some(o) if o.saved => {
            let id = o.stored.song.id;
            add_to_playlist(s, id);
        }
        Some(_) => s.toast("Save the song first"),
        None => s.toast("Open a song from the Songs list first"),
    }
}

pub fn undo_remove(s: &mut AppState) {
    s.ui.toast = None;
    ask(s, SongRequest::UndoRemove);
}

pub fn set_arrangement(s: &mut AppState, id: ArrangementId) {
    s.songs.menu = None;
    let entry = focus(s).and_then(|i| s.songs.items.get(i)).and_then(|i| i.entry);
    match (&mut s.songs.open, entry) {
        (Some(o), _) => {
            o.arrangement = Some(id);
            running::rebuild(s, None);
        }
        (None, Some(entry)) => ask(s, SongRequest::SetArrangement(entry, id)),
        _ => {}
    }
}

pub fn start_naming(s: &mut AppState, id: Option<PlaylistId>, tx: &mut Tx) {
    let name = id.and_then(|id| s.songs.library.playlists.iter().find(|p| p.id == id)).map(|p| p.name.clone()).unwrap_or_default();
    s.songs.menu = None;
    s.songs.naming = Some(Naming { id, edit: TextEdit::new(name) });
    tx.focus(NAME_KEY, true);
}

pub const NAME_KEY: &str = "playlist-name";

pub fn finish_naming(s: &mut AppState, tx: &mut Tx) {
    let Some(n) = s.songs.naming.take() else { return };
    tx.blur();
    let name = n.edit.text.trim().to_owned();
    if !name.is_empty() {
        ask(s, match n.id {
            Some(id) => SongRequest::RenamePlaylist(id, name),
            None => SongRequest::NewPlaylist(name),
        });
    }
}

/// Delete a song for good, once the operator has said yes.
pub fn delete(s: &mut AppState, song: SongId) {
    let on_air = live_key(s).filter(|k| running::song_of(k) == Some(song)).map(|_| song);
    ask(s, SongRequest::Delete { song, on_air });
}

fn reveal(s: &mut AppState, key: &CueKey) {
    s.songs.reveal = Some(card_key(key));
}

/// The key of a slide's card.
pub fn card_key(key: &CueKey) -> String {
    format!("slide-{}", key.0)
}

/// Escape on the Songs desk. True when it did something, so that it does not also Clear.
pub(crate) fn escape(s: &mut AppState, tx: &mut Tx) -> bool {
    let u = &mut s.songs;
    if u.ask.is_some() {
        dismiss(s, tx);
        return true;
    }
    if u.menu.take().is_some() || u.naming.take().is_some() {
        tx.blur();
        return true;
    }
    if tx.text_focused() {
        if tx.focused().is_some_and(|k| k.contains(SEARCH_KEY)) && !u.search.text.is_empty() {
            u.search.clear();
        } else {
            tx.blur();
        }
        return true;
    }
    match &u.mode {
        Mode::Show => false,
        Mode::Edit(_) => {
            cancel_edit(s);
            true
        }
        Mode::Find(_) => {
            close_find(s);
            true
        }
        Mode::Text => {
            s.songs.mode = Mode::Show;
            true
        }
    }
}

/// Bring the list up to date with what is typed.
pub(crate) fn search_now(s: &mut AppState) -> bool {
    let u = &mut s.songs;
    let mut now = Searched { text: u.search.text.clone(), shelf: u.shelf(), book: u.book, listed: u.listed.max(PAGE) };
    if !u.loaded || u.searched.as_ref() == Some(&now) {
        return false;
    }
    if u.searched.as_ref().is_some_and(|q| q.text != now.text) {
        u.listed = PAGE;
        now.listed = PAGE;
    }
    u.page = u.library.index.search(&Query { limit: now.listed, shelf: now.shelf, library: now.book, ..Query::new(now.text.clone()) });
    u.searched = Some(now);
    true
}

/// Every frame: search as the operator types, and keep the slide on screen in sight.
pub(crate) fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = search_now(s);
    changed |= edit::poll(s);
    changed |= find::poll(s, tx);
    changed |= following::poll(s);
    leaving::poll(s, tx);
    let live = live_key(s).cloned();
    if live != s.songs.seen_live {
        if let Some(k) = &live {
            reveal(s, k);
        }
        s.songs.seen_live = live;
    }
    if s.ui.product == Product::Songs
        && let Some(key) = s.songs.reveal.take()
    {
        tx.scroll_center_unless_visible_in_instant(GRID_KEY, key);
    }
    changed
}

/// What `Core` said about a step past either end is worth telling.
pub(crate) fn is_end(o: &Outcome) -> bool {
    matches!(o, Outcome::NoOp("End of playlist" | "Start of playlist"))
}
