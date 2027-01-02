//! Closing Rhema with a song that is not saved: it asks first.

use rune::Tx;

use super::{Ask, Mode, save_edit};
use crate::AppState;
use crate::themes::{self, Then};

/// Whether the app may close now. When it may not, the question is on screen.
pub(crate) fn may_close(s: &mut AppState, then: Then) -> bool {
    match &s.songs.mode {
        Mode::Edit(e) if e.changed() => {
            s.songs.ask = Some(Ask::Leaving(then));
            false
        }
        _ => true,
    }
}

/// "Save song". The app closes once the library says it is saved; a refusal keeps it open.
pub fn save_and_close(s: &mut AppState, tx: &mut Tx) {
    let Some(Ask::Leaving(then)) = s.songs.ask.take() else { return };
    save_edit(s);
    if s.songs.editing().is_some_and(|e| e.saving) {
        s.songs.closing = Some(then);
    } else {
        // It can't be saved as it is, and the message says why.
        stay(s, tx);
    }
}

pub fn close_without_saving(s: &mut AppState, tx: &mut Tx) {
    let Some(Ask::Leaving(then)) = s.songs.ask.take() else { return };
    s.songs.mode = Mode::Show;
    close(s, then, tx);
}

/// Takes the question away without an answer.
pub fn dismiss(s: &mut AppState, tx: &mut Tx) {
    if matches!(s.songs.ask.take(), Some(Ask::Leaving(_))) {
        stay(s, tx);
    }
}

fn stay(s: &mut AppState, tx: &mut Tx) {
    s.songs.closing = None;
    s.ui.product = crate::Product::Songs;
    tx.cancel_quit();
}

pub(super) fn poll(s: &mut AppState, tx: &mut Tx) {
    let Some(then) = s.songs.closing else { return };
    match &s.songs.mode {
        Mode::Edit(e) if e.saving => {}
        Mode::Edit(_) => stay(s, tx),
        _ => {
            s.songs.closing = None;
            close(s, then, tx);
        }
    }
}

/// A theme that is not saved gets its own question.
fn close(s: &mut AppState, then: Then, tx: &mut Tx) {
    if themes::leave(s, then) {
        if then == Then::CloseWindow { tx.close_window() } else { tx.quit() }
    }
}
