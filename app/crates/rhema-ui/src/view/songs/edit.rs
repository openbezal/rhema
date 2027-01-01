//! Edit, and Paste words: the words on the left, the slides they make on the right.

use rune::{El, ScrollSpec, col, icon, row, text, text_input};

use super::super::widgets::{Size, Variant, button, choice, disabled, grow, menu, segments, zone, zone_header};
use super::{field, note, part_colour, show};
use crate::songs::{self, Editor, Menu, Mode, TITLE_KEY, WORDS_KEY};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, icons};

fn editor(s: &mut AppState) -> Option<&mut Editor> {
    match &mut s.songs.mode {
        Mode::Edit(e) => Some(e),
        _ => None,
    }
}

macro_rules! edit_of {
    ($name:ident) => {
        |s: &mut AppState| match &mut s.songs.mode {
            Mode::Edit(e) => &mut e.$name,
            _ => &mut s.songs.spare,
        }
    };
}

pub fn panel(s: &AppState, e: &Editor, width: f32) -> El {
    let t = &*NAVE;
    let title = text_input(&e.title, ty::ZONE_TITLE)
        .key(TITLE_KEY)
        .label("Song title")
        .single_line()
        .placeholder("Song title", t.mute)
        .color(t.ink)
        .grow(1.0)
        .shrink()
        .on_edit(edit_of!(title))
        .on_submit(|_: &mut AppState, tx: &mut rune::Tx| tx.blur());
    let mut header = zone_header("", None).child(title);
    header = if e.asking {
        header
            .child(text("Discard your changes?").font(ty::META).color(t.warn))
            .child(show::quiet("keep-editing", "Keep editing").on_press(|s: &mut AppState| {
                if let Some(e) = editor(s) {
                    e.asking = false;
                }
            }))
            .child(button(Some("Discard"), None, Variant::Neutral, Size::Regular).key("discard-song").on_press(songs::cancel_edit))
    } else {
        let mut save = button(Some("Save song"), None, Variant::Primary, Size::Regular).key("save-song").help(concat!("Save (", crate::keymap::cmd!("S"), ")")).on_press(songs::save_edit);
        if e.saving || !e.changed() {
            save = disabled(save);
        }
        let mut h = header.child(show::quiet("cancel-song", "Cancel").on_press(songs::cancel_edit));
        if e.is_new() {
            h = h.child(button(Some("Show without saving"), None, Variant::Neutral, Size::Regular).key("show-unsaved").on_press(songs::show_unsaved));
        } else {
            let (song, title) = (e.song.id, e.song.title.clone());
            h = h.child(text(if e.changed() { "Not saved yet" } else { "Saved" }).font(ty::META).color(t.mute)).child(
                button(None, Some(&icons::TRASH), Variant::Quiet, Size::Regular).key("delete-song").label("Delete song").help("Delete this song").on_press(move |s: &mut AppState| s.songs.ask = Some(songs::Ask::DeleteSong { song, title: title.clone() })),
            );
        }
        h.child(save)
    };
    if !e.is_new() {
        header = header.child(show::mode_switch(s));
    }

    let order = e.order();
    let mut parts = row().px(sp::S4).pb(sp::S3).gap(6.0).min_h(42.0).flex_wrap().items_center().child(text("Sung in this order").font(ty::META).color(t.mute).mr(sp::S1));
    for (id, g) in &order {
        let (id, colour) = (*id, part_colour(Some(g.kind)));
        parts = parts.child(
            row().h(30.0).pl(sp::S3).pr(sp::S1).gap(2.0).radius(r::SM).items_center().fill(colour.alpha(0.12)).child(text(g.name.clone()).font(ty::SMALL_BUTTON).color(colour)).child(
                row()
                    .key(format!("part-remove-{id:?}"))
                    .role("button")
                    .label(format!("Take {} out", g.name))
                    .focusable(true)
                    .size(22.0, 22.0)
                    .radius(r::XS)
                    .items_center()
                    .justify_center()
                    .hover_fill(colour.alpha(0.2))
                    .child(icon(&icons::X, 12.0).color(colour.alpha(0.8)))
                    .on_press(move |s: &mut AppState| songs::remove_part(s, id)),
            ),
        );
    }
    if !e.song.groups().is_empty() {
        parts = parts.child(button(Some("Add part"), Some(&icons::PLUS), Variant::Quiet, Size::Small).key("add-part").on_press(|s: &mut AppState| {
            s.songs.menu = if s.songs.menu == Some(Menu::Parts) { None } else { Some(Menu::Parts) };
        }));
    }

    let inner = width - 2.0 * sp::S4;
    let half = ((inner - sp::S4) / 2.0).floor();
    let words = col()
        .w(half)
        .min_h(0.0)
        .gap(sp::S2)
        .child(row().h(28.0).gap(sp::S2).items_center().child(text("Words").font(ty::BASE_STRONG).color(t.ink)).child(text("Paste or type here").font(ty::META).color(t.mute)))
        .child(
            col().key("song-words-box").grow(1.0).min_h(0.0).padding(sp::S4).radius(r::MD).fill(t.well).scroll(ScrollSpec::default()).child(
                text_input(&e.words, ty::BASE)
                    .key(WORDS_KEY)
                    .label("Words")
                    .placeholder("[Verse 1]\nThe first lines…\n\n[Chorus]\nThe chorus…", t.mute)
                    .color(t.ink)
                    .return_inserts_newline(true)
                    .min_h(200.0)
                    .on_edit(edit_of!(words)),
            ),
        );
    let lines = segments("lines-per-slide", "Lines on each slide", &["1", "2", "3", "4"], Some(usize::from(e.lines()).saturating_sub(1)), |s, i| songs::set_lines(s, i as u8 + 1)).w(132.0);
    let mut head = row().h(28.0).gap(sp::S2).items_center().child(text("Slides").font(ty::BASE_STRONG).color(t.ink));
    if e.cleaned > 0 {
        let n = e.cleaned;
        head = head.child(text(format!("{n} {} left out", if n == 1 { "line" } else { "lines" })).font(ty::META).color(t.mute).help("Chords, links and other lines that are not sung"));
    }
    let head = head.child(grow()).child(text("Lines on each").font(ty::META).color(t.mute)).child(lines);
    let mut slides = col().key("edit-slides").grow(1.0).min_h(0.0).gap(sp::S2).scroll(ScrollSpec::default());
    if e.song.groups().is_empty() {
        slides = slides.child(note("The slides show here as you type. A name in square brackets, like [Chorus], starts a new part."));
    }
    for g in e.song.groups() {
        slides = slides.child(text(g.name.clone()).font(ty::BASE_STRONG).color(part_colour(Some(g.kind))).pt(sp::S1));
        slides = slides.children(g.slides.iter().map(|sl| {
            let mut c = col().px(sp::S3).py(sp::S2).gap(sp::S1).radius(r::MD).fill(t.well).child(text(sl.lines.join("\n")).font(ty::BASE_MEDIUM).color(t.ink).wrap());
            if let Some(cap) = &sl.caption {
                c = c.child(text(cap.clone()).font(ty::META).color(t.soft).wrap());
            }
            c
        }));
    }
    let slides = col().w(half).min_h(0.0).gap(sp::S2).child(head).child(slides);

    let part = ((inner - 4.0 * sp::S2) / 5.0).floor();
    let detail = |label: &str, f: El| col().w(part).gap(sp::S1).child(text(label.to_owned()).font(ty::META).color(t.mute)).child(f);
    let done = |_: &mut AppState, tx: &mut rune::Tx| tx.blur();
    let details = row()
        .px(sp::S4)
        .py(sp::S4)
        .gap(sp::S2)
        .child(detail("Singer", field("song-singer", "Singer", &e.singer, "", edit_of!(singer), done)))
        .child(detail("Writers", field("song-author", "Writers", &e.author, "", edit_of!(author), done)))
        .child(detail("Hymn number", field("song-hymn", "Hymn number", &e.hymn, "", edit_of!(hymn), done)))
        .child(detail("CCLI number", field("song-ccli", "CCLI number", &e.ccli, "", edit_of!(ccli), done)))
        .child(detail("Copyright", field("song-copyright", "Copyright", &e.copyright, "", edit_of!(copyright), done)));

    let z = zone("song-editor").grow(1.0).child(header).child(parts).child(row().grow(1.0).min_h(0.0).px(sp::S4).gap(sp::S4).child(words).child(slides)).child(details);
    if s.songs.menu != Some(Menu::Parts) {
        return z;
    }
    let mut m = menu("part-menu").absolute(sp::S4, sp::ZONE_HEADER + 38.0).w(220.0);
    for g in e.song.groups() {
        let id = g.id;
        m = m.child(choice(format!("part-add-{id:?}"), "menuitem", &g.name, None, false).on_press(move |s: &mut AppState| songs::add_part(s, id)));
    }
    z.child(m.on_escape(|s: &mut AppState, _: &mut rune::Tx| s.songs.menu = None))
}

