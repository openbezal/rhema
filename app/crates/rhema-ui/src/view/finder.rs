//! Search everything: a field and what was found, over whatever page is open. The top bar stays
//! free, so LIVE, Black and Clear are always at hand.

use rune::{El, ScrollSpec, Shadow, Tx, col, el, icon, row, text, text_input};

use super::widgets::grow;
use crate::finder::{self, FIELD_KEY, Finder, Found, LIST_KEY};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, icons};

const WIDTH: f32 = 640.0;
/// It keeps its size while typing, so nothing moves under the pointer.
const HEIGHT: f32 = 480.0;
const ROW: f32 = 36.0;

pub(super) fn over(f: &Finder, w: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let body = (hgt - sp::TOP_BAR).max(0.0);
    let (pw, ph) = (WIDTH.min(w - 2.0 * sp::S4), HEIGHT.min(body - 2.0 * sp::S4));
    let field = row().h(sp::TOP_BAR).px(sp::S4).gap(sp::S3).items_center().child(icon(&icons::SEARCH, sp::ICON).color(t.mute)).child(
        text_input(&f.edit, ty::LIVE_WORDS)
            .key(FIELD_KEY)
            .label("Search everything")
            .single_line()
            .placeholder("Verse, song, setting or action", t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| match &mut s.ui.finder {
                Some(f) => &mut f.edit,
                None => &mut s.songs.spare,
            }),
    );
    let mut list = col().key(LIST_KEY).role("listbox").label("Found").grow(1.0).min_h(0.0).px(sp::S2).pb(sp::S2).scroll(ScrollSpec::default());
    if f.found.is_empty() {
        list = list.child(text("Nothing found. Try fewer words, or a verse like John 3 16.").font(ty::BASE).color(t.mute).wrap().px(sp::S2).py(sp::S2));
    }
    let mut group = None;
    for (i, x) in f.found.iter().enumerate() {
        if group != Some(x.group) {
            group = Some(x.group);
            list = list.child(text(x.group.label()).key(format!("found-group-{i}")).role("heading").font(ty::META_STRONG).color(t.mute).px(sp::S2).pt(sp::S2).pb(sp::S1));
        }
        list = list.child(line(i, x, i == f.at));
    }
    let keys = row().h(32.0).px(sp::S4).gap(sp::S4).items_center().children(
        [("↑ ↓", "Move"), ("Enter", "Choose"), ("Esc", "Close")]
            .map(|(k, what)| row().gap(6.0).child(text(k).font(ty::META_STRONG).color(t.soft)).child(text(what).font(ty::META).color(t.mute))),
    );
    let panel = col()
        .key("finder")
        .role("dialog")
        .label("Search everything")
        .absolute(((w - pw) / 2.0).floor(), sp::S4)
        .size(pw, ph)
        .radius(r::ZONE)
        .clip_rounded(r::ZONE)
        .fill(t.raise)
        .box_shadow(Shadow { x: 0.0, y: 12.0, blur: 32.0, spread: 0.0, color: t.drop, inset: false })
        // A click between the rows must not close it.
        .on_press(|_: &mut AppState| {})
        .child(field)
        .child(list)
        .child(keys);
    let shade = el().key("finder-shade").absolute(0.0, 0.0).size(w, body).fill(t.scrim).on_press(|s: &mut AppState, tx: &mut Tx| finder::close(s, tx));
    col().absolute(0.0, sp::TOP_BAR).size(w, body).child(shade).child(panel)
}

fn line(i: usize, x: &Found, on: bool) -> El {
    let t = &*NAVE;
    let mut it = row()
        .key(finder::row_key(i))
        .role("option")
        .label(if x.note.is_empty() { x.title.clone() } else { format!("{}, {}", x.title, x.note) })
        .checked(on)
        .h(ROW)
        .min_h(ROW)
        .px(sp::S2)
        .gap(sp::S3)
        .radius(r::SM)
        .items_center()
        .child(icon(x.glyph, sp::ICON).color(if on { t.accent } else { t.mute }))
        .child(text(x.title.clone()).font(ty::BASE_MEDIUM).color(t.ink).max_w(WIDTH * 0.55).truncate());
    it = if x.note.is_empty() { it.child(grow()) } else { it.child(text(x.note.clone()).font(ty::META).color(t.mute).grow(1.0).flex_basis(0.0).min_w(0.0).truncate()) };
    if !x.hint.is_empty() {
        it = it.child(text(x.hint).font(ty::META).color(t.mute));
    }
    it = if on { it.fill(t.chosen) } else { it.hover_fill(t.hover) };
    it.on_press(move |s: &mut AppState, tx: &mut Tx| finder::choose(s, i, tx))
}

