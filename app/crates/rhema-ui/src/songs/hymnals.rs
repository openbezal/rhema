//! The Hymnals side of the Songs list: the books Rhema provides, kept apart from the church's songs.

use rhema_songs::model::LibraryId;
use rhema_songs::search::Shelf;

use super::{SongRequest, ask};
use crate::AppState;

/// What the button brought in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pulled {
    pub books: usize,
    pub added: usize,
    pub corrected: usize,
    /// Edited here, so left as they are although the new version differs.
    pub kept: usize,
}

pub fn show_shelf(s: &mut AppState, shelf: Shelf) {
    let u = &mut s.songs;
    // A second click on Hymnals goes back to the list of books.
    u.book = None;
    u.shelf = shelf;
    u.listed = 0;
}

pub fn open_book(s: &mut AppState, book: Option<LibraryId>) {
    s.songs.book = book;
    s.songs.listed = 0;
    s.songs.search.clear();
}

/// The list shows the books themselves, not hymns.
pub fn shows_books(s: &AppState) -> bool {
    let u = &s.songs;
    u.shelf == Shelf::Hymnals && u.book.is_none() && u.search.text.trim().is_empty()
}

/// Brings in every hymnal and every correction there is.
pub fn pull(s: &mut AppState) {
    if !s.songs.pulling {
        s.songs.pulling = true;
        ask(s, SongRequest::PullHymnals);
    }
}

pub(super) fn pulled(s: &mut AppState, r: Result<Pulled, String>) {
    s.songs.pulling = false;
    s.toast(r.map_or_else(|why| why, words));
}

fn hymns(n: usize) -> String {
    format!("{n} {}", if n == 1 { "hymn" } else { "hymns" })
}

fn words(p: Pulled) -> String {
    let mut done = Vec::new();
    if p.added > 0 {
        done.push(format!("{} added", hymns(p.added)));
    }
    if p.corrected > 0 {
        done.push(format!("{} corrected", hymns(p.corrected)));
    }
    if done.is_empty() {
        done.push("Your hymnals are up to date".into());
    }
    if p.kept > 0 {
        done.push(format!("{} you edited kept", hymns(p.kept)));
    }
    done.join(" \u{b7} ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_button_did_in_words() {
        let p = |added, corrected, kept| words(Pulled { books: 1, added, corrected, kept });
        assert_eq!(p(0, 0, 0), "Your hymnals are up to date");
        assert_eq!(p(2159, 0, 0), "2159 hymns added");
        assert_eq!(p(3, 1, 2), "3 hymns added \u{b7} 1 hymn corrected \u{b7} 2 hymns you edited kept");
    }
}
