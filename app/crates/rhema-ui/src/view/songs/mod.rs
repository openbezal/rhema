//! The Songs desk (10-songs §1): Playlist and Songs, the slides, and what is on screen. The right
//! column is the Bible desk's, so nothing in it moves when the operator switches.

mod ask;
mod edit;
mod find;
mod list;
mod quick;
mod show;

use rhema_songs::parse::GroupKind;
use rune::{Color, El, TextEdit, col, row, text, text_input};

use super::screens;
use super::widgets::{Size, Variant, button};
use crate::songs::{self, Mode};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, columns};

pub use ask::dialog;

/// The colour of a part, always shown with its name (SONG-62).
pub(super) fn part_colour(kind: Option<GroupKind>) -> Color {
    use GroupKind::*;
    let t = &*NAVE;
    match kind {
        None | Some(Lyrics | Custom) => t.soft,
        Some(Verse | Leader | Call | Solo) => t.part_verse,
        Some(Chorus | Refrain | Hook | Choir | Congregation | All | Response) => t.part_chorus,
        Some(PreChorus | PostChorus) => t.part_pre,
        Some(Bridge | Vamp | Break | KeyChange) => t.part_bridge,
        Some(Tag | Coda | Ending | AdLib | Outro | Title | Intro | Spoken | Interlude | Instrumental | Turnaround) => t.part_tag,
    }
}

pub fn desk(s: &AppState, w: f32, body_h: f32) -> El {
    let [c1, c2, c3, c4] = columns(w);
    let middle = c2 + sp::S2 + c3;
    let height = (body_h - sp::TOP_BAR - sp::S2).max(0.0);
    let column = |width: f32| col().w(width).h(height).gap(sp::S2).min_h(0.0);
    let work = match &s.songs.mode {
        Mode::Show => show::panel(s, middle),
        Mode::Edit(e) => edit::panel(s, e, middle),
        Mode::Find(f) => find::panel(s, f, middle),
        Mode::Text => quick::panel(s, middle),
    };
    let mut right = column(c4).child(screens::main_output(s, c4));
    if songs::wants_preview(s) {
        right = right.child(screens::preview(s, c4));
    }
    let right = right.child(screens::live_display(s));
    row()
        .key("songs-columns")
        .gap(sp::S2)
        .px(sp::S2)
        .pb(sp::S2)
        .min_h(0.0)
        .child(column(c1).child(list::playlist(s, c1)).child(list::songs(s)))
        .child(column(middle).child(work))
        .child(right)
}

/// A well with a one-line text field in it.
fn field(key: &str, label: &str, edit: &TextEdit, hint: &str, of: impl for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static, enter: impl Fn(&mut AppState, &mut rune::Tx) + 'static) -> El {
    let t = &*NAVE;
    row().h(h::BUTTON).px(sp::S3).radius(r::MD).fill(t.well).items_center().min_w(0.0).child(
        text_input(edit, ty::BASE_MEDIUM)
            .key(key.to_owned())
            .label(label.to_owned())
            .single_line()
            .placeholder(hint.to_owned(), t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(of)
            .on_submit(enter),
    )
}

fn small(key: &str, label: &str) -> El {
    button(Some(label), None, Variant::Neutral, Size::Small).key(key.to_owned())
}

fn note(words: impl Into<String>) -> El {
    text(words.into()).font(ty::BASE).color(NAVE.mute).wrap()
}
