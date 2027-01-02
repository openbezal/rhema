//! Bringing songs in from files, and the questions that come up.

use std::path::PathBuf;

use rhema_songs::exchange::Book;
use rhema_songs::model::{PlaylistId, SongId};
use rhema_songs::store::Choice;
use rune::{FileDialogOptions, TextEdit, Tx};

use super::{SongRequest, ask};
use crate::AppState;
use crate::themes::Then;

#[expect(clippy::large_enum_variant, reason = "there is only ever one")]
pub enum Ask {
    /// Which programs songs can come from, before the file window.
    Import,
    /// Hymns: which book are they from?
    Book { paths: Vec<PathBuf>, name: TextEdit, code: TextEdit },
    /// Songs with the same title are in the library already.
    Same { paths: Vec<PathBuf>, book: Option<Book>, same: usize, total: usize },
    /// What could not be brought in, and why.
    Skipped { summary: String, lines: Vec<String> },
    /// The song in the editor.
    DeleteSong { song: SongId, title: String },
    DeletePlaylist(PlaylistId),
    /// Rhema is closing with a song that is not saved.
    Leaving(Then),
}

pub const BOOK_KEY: &str = "book-name";

pub fn open_import(s: &mut AppState) {
    s.songs.ask = Some(Ask::Import);
}

pub fn choose_files(tx: &mut Tx) {
    let options = FileDialogOptions { title: "Choose song files or a folder".into(), allow_directories: true, ..FileDialogOptions::default() };
    tx.open_files(options, |s: &mut AppState, r, _: &mut Tx| match r {
        Ok(Some(paths)) if !paths.is_empty() => {
            s.toast("Reading the files\u{2026}");
            ask(s, SongRequest::Import { paths, book: None, same: None });
        }
        Ok(_) => {}
        Err(e) => s.toast(format!("The file window did not open: {e}")),
    });
}

/// "ghs-corrected.json" is probably GHS.
pub(super) fn ask_book(s: &mut AppState, paths: Vec<PathBuf>) {
    let stem = paths.first().and_then(|p| p.file_stem()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let code: String = stem.chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_uppercase();
    let known = code.starts_with(|c: char| c.is_ascii_alphabetic()) && code.len() <= 5;
    let name = if code == "GHS" { "Gospel Hymns and Songs" } else { "" };
    s.songs.ask = Some(Ask::Book { paths, name: TextEdit::new(name), code: TextEdit::new(if known { code } else { String::new() }) });
}

pub fn name_book(s: &mut AppState) {
    let Some(Ask::Book { paths, name, code }) = &s.songs.ask else { return };
    let book = Book { name: name.text.trim().to_owned(), code: code.text.trim().to_uppercase() };
    if book.name.is_empty() || book.code.is_empty() {
        s.toast("Give the book a name and a short code");
        return;
    }
    let paths = paths.clone();
    s.songs.ask = None;
    super::show_shelf(s, rhema_songs::search::Shelf::Hymnals);
    ask(s, SongRequest::Import { paths, book: Some(book), same: None });
}

pub fn answer(s: &mut AppState, choice: Choice) {
    if let Some(Ask::Same { paths, book, .. }) = s.songs.ask.take() {
        ask(s, SongRequest::Import { paths, book, same: Some(choice) });
    }
}
