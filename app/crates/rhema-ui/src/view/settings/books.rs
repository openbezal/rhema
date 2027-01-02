//! Book names: what the church calls each book of the Bible, all 66 on one page.

use rhema_core::canon::{BOOKS, BookInfo};
use rune::{El, col, row, text};

use super::super::widgets::{zone, zone_header};
use super::parts::{body, note, typed_box};
use crate::AppState;
use crate::theme::{NAVE, sp, ty};

const COLUMNS: usize = 4;
/// A renamed book has its usual name after the box, which gives up the room.
const LEAST_W: f32 = 80.0;

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let col_w = ((room - 2.0 * sp::S4 - (COLUMNS - 1) as f32 * sp::S4) / COLUMNS as f32).floor();
    let columns = BOOKS.chunks(BOOKS.len().div_ceil(COLUMNS)).map(|books| col().w(col_w).gap(sp::S1).children(books.iter().map(|b| line(s, b))));
    zone("settings-books").w(room).h(hgt).child(zone_header("Book names", None)).child(
        body("book-names")
            .gap(sp::S3)
            .child(note("Click a name to change it on screen and on the desk. Empty it to get the usual name back."))
            .child(row().gap(sp::S4).children(columns)),
    )
}

fn line(s: &AppState, b: &BookInfo) -> El {
    let own = s.core.book_names.get(&b.number);
    let shown = own.map_or(b.english, |n| n);
    let name = typed_box(s, b.usfm, b.english, shown, shown.to_owned(), LEAST_W).grow(1.0);
    let line = row().key(format!("book-{}", b.usfm)).gap(sp::S2).items_center().child(name);
    if own.is_some() { line.child(text(b.english).font(ty::META).color(NAVE.mute)) } else { line }
}
