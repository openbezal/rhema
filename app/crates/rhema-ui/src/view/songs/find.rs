//! Find a song online: results on the left, the chosen song's words on the right.

use rhema_songs::online::FindError;
use rune::{El, ScrollSpec, col, icon, row, text, text_input};

use super::super::widgets::{Size, Variant, button, disabled, grow, zone, zone_header};
use super::{note, part_colour, show, small};
use crate::songs::{self, FIND_KEY, Find, FindState, Hit, Mode};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

pub fn panel(s: &AppState, f: &Find, width: f32) -> El {
    let t = &*NAVE;
    let header = zone_header("Find a song online", None).child(grow()).child(show::quiet("cancel-find", "Cancel").on_press(songs::close_find));
    let search = row().h(h::BUTTON).mx(sp::S4).mb(sp::S3).px(sp::S3).gap(sp::S2).radius(r::MD).fill(t.well).items_center().child(icon(&icons::SEARCH, sp::ICON).color(t.mute)).child(
        text_input(&f.search, ty::BASE_MEDIUM)
            .key(FIND_KEY)
            .label("Song or artist")
            .single_line()
            .placeholder("Song name, with the artist if you know it", t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| match &mut s.songs.mode {
                Mode::Find(f) => &mut f.search,
                _ => &mut s.songs.spare,
            })
            .on_submit(|s: &mut AppState, _: &mut rune::Tx| songs::search_online(s)),
    );
    let say = |words: &str| col().grow(1.0).px(sp::S4).child(note(words));
    let body = match &f.state {
        FindState::Empty => say("Type a song name. The words come from a free lyrics site, so check them before you use them."),
        FindState::Searching => say("Searching…"),
        FindState::Done(hits) if hits.is_empty() => say("Nothing found. Try fewer words, or use Paste words."),
        FindState::Failed(FindError::EmptySearch) => say("Type a song name first."),
        FindState::Failed(e) => say(&e.to_string()).gap(sp::S3).items_start().child(small("find-again", "Try again").on_press(songs::search_online)),
        FindState::Done(hits) => results(s, f, hits, width),
    };
    zone("find-song").grow(1.0).child(header).child(search).child(body).child(foot(f))
}

fn foot(f: &Find) -> El {
    let t = &*NAVE;
    let mut edit = button(Some("Edit first"), None, Variant::Neutral, Size::Regular).key("find-edit").on_press(songs::edit_found);
    let mut add = button(Some("Add to songs"), None, Variant::Primary, Size::Regular).key("find-add").on_press(songs::add_found);
    if f.chosen().is_none() {
        (edit, add) = (disabled(edit), disabled(add));
    }
    row()
        .px(sp::S4)
        .py(sp::S4)
        .gap(sp::S2)
        .items_center()
        .child(text("Check the words before you use them. Your church needs permission to show them, such as a CCLI licence.").font(ty::META).color(t.mute).wrap().grow(1.0).shrink().min_w(0.0).mr(sp::S4))
        .child(edit)
        .child(add)
}

fn results(s: &AppState, f: &Find, hits: &[Hit], width: f32) -> El {
    let t = &*NAVE;
    let left = (width * 0.4).floor();
    let rows = hits.iter().enumerate().map(|(i, h)| {
        let have = !s.songs.library.index.with_title(&h.found.title).is_empty();
        let n = h.found.parts;
        let side = if have { "In your songs".to_owned() } else { format!("{n} {}", if n == 1 { "part" } else { "parts" }) };
        let line = row()
            .key(format!("found-{i}"))
            .role("listitem")
            .label(h.found.title.clone())
            .gap(sp::S2)
            .px(sp::S2)
            .py(sp::S2)
            .radius(r::MD)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(text(h.found.title.clone()).font(ty::BASE_STRONG).color(t.ink).truncate())
                    .child(text(h.found.artist.clone()).font(ty::META).color(t.mute).truncate()),
            )
            .child(text(side).font(ty::META).color(t.mute))
            .on_press(move |s: &mut AppState| {
                if let Mode::Find(f) = &mut s.songs.mode {
                    f.chosen = i;
                }
            });
        if f.chosen == i { line.fill(t.sel) } else { line.hover_fill(t.zone2) }
    });
    let list = col().key("found-list").w(left - sp::S2).min_h(0.0).pl(sp::S2).scroll(ScrollSpec::default()).children(rows);
    let mut out = row().grow(1.0).min_h(0.0).gap(sp::S4).pr(sp::S4).child(list);
    if let Some(h) = f.chosen() {
        let mut words = col().key(format!("found-words-{}", f.chosen)).grow(1.0).min_h(0.0).padding(sp::S4).gap(sp::S2).radius(r::MD).fill(t.well).scroll(ScrollSpec::default());
        for g in h.song.groups() {
            words = words.child(text(g.name.clone()).font(ty::BASE_STRONG).color(part_colour(Some(g.kind))).pt(sp::S1));
            words = words.children(g.slides.iter().map(|sl| text(sl.lines.join("\n")).font(ty::BASE).color(t.ink).wrap()));
        }
        let title = row()
            .gap(sp::S2)
            .h(28.0)
            .items_center()
            .child(text(h.found.title.clone()).font(ty::BASE_STRONG).color(t.ink).shrink().truncate())
            .child(text(h.found.artist.clone()).font(ty::META).color(t.mute).shrink().truncate());
        out = out.child(col().grow(1.0).shrink().flex_basis(0.0).min_w(0.0).min_h(0.0).gap(sp::S2).child(title).child(words));
    }
    out
}
