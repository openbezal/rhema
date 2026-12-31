//! Questions about importing and deleting songs.

use rhema_songs::store::Choice;
use rune::{El, ScrollSpec, Tx, col, row, text};

use super::super::widgets::{Size, Variant, button, grow};
use super::{field, note};
use crate::AppState;
use crate::songs::{self, Ask, BOOK_KEY, SongRequest, ask};
use crate::theme::{NAVE, r, sp, ty};

fn cancel(label: &str) -> El {
    button(Some(label), None, Variant::Neutral, Size::Regular).key("song-ask-cancel").on_press(songs::dismiss)
}

/// Where each program keeps its songs.
const SOURCES: [(&str, &str); 6] = [
    ("EasyWorship", "Its data folder, or Songs.db and SongWords.db. A saved schedule works too."),
    ("ProPresenter", "Its Libraries folder, or any song files from version 4 and later."),
    ("OpenLP", "Its songs.sqlite file."),
    ("VideoPsalm", "Its Songbooks folder, or one songbook."),
    ("Hymn books", "A JSON file, or a folder with one text file for each hymn."),
    ("Other songs", "Text files, OpenLyrics files, or songs saved from Rhema."),
];

fn act(key: &str, label: &str, variant: Variant) -> El {
    button(Some(label), None, variant, Size::Regular).key(key.to_owned())
}

pub fn dialog(a: &Ask) -> El {
    let t = &*NAVE;
    let (title, body, buttons): (String, Vec<El>, Vec<El>) = match a {
        Ask::Import => (
            "Import songs".into(),
            vec![
                note("Rhema copies the songs. Nothing changes in the other program."),
                col().gap(sp::S3).children(SOURCES.iter().map(|(name, what)| {
                    row()
                        .gap(sp::S3)
                        .child(text(*name).font(ty::BASE).color(t.ink).w(112.0).min_w(112.0))
                        .child(text(*what).font(ty::BASE).color(t.soft).wrap().grow(1.0))
                })),
            ],
            vec![
                cancel("Cancel"),
                act("import-choose", "Choose files", Variant::Primary).on_press(|s: &mut AppState, tx: &mut Tx| {
                    s.songs.ask = None;
                    songs::choose_files(tx);
                }),
            ],
        ),
        Ask::Book { name, code, .. } => (
            "Which hymn book is this?".into(),
            vec![
                note("The short code is what people type before a number, like GHS 202."),
                field(
                    BOOK_KEY,
                    "Book name",
                    name,
                    "Book name",
                    |s| match &mut s.songs.ask {
                        Some(Ask::Book { name, .. }) => name,
                        _ => &mut s.songs.spare,
                    },
                    |s, _| songs::name_book(s),
                ),
                field(
                    "book-code",
                    "Short code",
                    code,
                    "Short code",
                    |s| match &mut s.songs.ask {
                        Some(Ask::Book { code, .. }) => code,
                        _ => &mut s.songs.spare,
                    },
                    |s, _| songs::name_book(s),
                ),
            ],
            vec![cancel("Cancel"), act("book-import", "Import", Variant::Primary).on_press(songs::name_book)],
        ),
        Ask::Same { same, total, .. } => (
            format!("{same} of these {total} songs {} already in your library", if *same == 1 { "is" } else { "are" }),
            vec![note("Replace puts the new words in place of yours. Keep both adds a second copy.")],
            vec![
                cancel("Cancel"),
                act("same-skip", "Skip them", Variant::Neutral).on_press(|s: &mut AppState| songs::answer(s, Choice::Skip)),
                act("same-both", "Keep both", Variant::Neutral).on_press(|s: &mut AppState| songs::answer(s, Choice::KeepBoth)),
                act("same-replace", "Replace", Variant::Primary).on_press(|s: &mut AppState| songs::answer(s, Choice::Replace)),
            ],
        ),
        Ask::Skipped { summary, lines } => (
            summary.clone(),
            vec![note("These were left out:"), col().key("skipped-list").max_h(280.0).gap(sp::S2).scroll(ScrollSpec::default()).children(lines.iter().map(|l| text(l.clone()).font(ty::BASE).color(t.soft).wrap()))],
            vec![cancel("OK")],
        ),
        Ask::DeleteSong { song, title } => (
            format!("Delete \u{201c}{title}\u{201d}?"),
            vec![note("It is also taken out of every playlist. This can't be undone.")],
            vec![
                cancel("Cancel"),
                act("song-delete-ok", "Delete song", Variant::Primary).on_press({
                    let song = *song;
                    move |s: &mut AppState| {
                        s.songs.ask = None;
                        songs::delete(s, song);
                    }
                }),
            ],
        ),
        Ask::Leaving(_) => (
            "Save this song before you close Rhema?".into(),
            vec![note("Your changes are lost if you don't save them.")],
            vec![
                cancel("Cancel"),
                act("leave-discard", "Don't save", Variant::Neutral).on_press(songs::close_without_saving),
                act("leave-save", "Save song", Variant::Primary).on_press(songs::save_and_close),
            ],
        ),
        Ask::DeletePlaylist(id) => {
            let id = *id;
            (
                "Delete this playlist?".into(),
                vec![note("The songs in it stay in your library. This can't be undone.")],
                vec![
                    cancel("Cancel"),
                    act("playlist-delete-ok", "Delete playlist", Variant::Primary).on_press(move |s: &mut AppState| {
                        s.songs.ask = None;
                        ask(s, SongRequest::DeletePlaylist(id));
                    }),
                ],
            )
        }
    };
    col()
        .key("song-ask")
        .role("dialog")
        .label(title.clone())
        .modal_trap()
        .w(if matches!(a, Ask::Import) { 520.0 } else { 460.0 })
        .padding(sp::S5)
        .gap(sp::S4)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(text(title).font(ty::ZONE_TITLE).color(t.ink).role("heading").wrap())
        .children(body)
        .child(row().gap(sp::S2).child(grow()).children(buttons))
        .on_escape(songs::dismiss)
}
