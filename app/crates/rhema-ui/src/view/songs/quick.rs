//! Quick text: ready-made texts on the left, the words on the right.

use rhema_songs::model::Template;
use rune::{El, ScrollSpec, col, row, text, text_input};

use super::super::set_hover;
use super::super::widgets::{Size, Variant, button, grow, zone, zone_header};
use super::{field, note, show, small};
use crate::songs::{self, Mode, TEXT_KEY};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, icons};

pub fn panel(s: &AppState, width: f32) -> El {
    let t = &*NAVE;
    let header = zone_header("Quick text", None)
        .child(grow())
        .child(show::quiet("quick-cancel", "Cancel").on_press(|s: &mut AppState| s.songs.mode = Mode::Show))
        .child(button(Some("Add to playlist"), None, Variant::Neutral, Size::Regular).key("quick-add").on_press(songs::add_quick))
        .child(button(Some("Put in Preview"), None, Variant::Primary, Size::Regular).key("quick-preview").on_press(songs::preview_quick));
    let left = (width * 0.32).floor();
    // The words of a countdown come with Timers.
    let ready = s.songs.library.templates.iter().filter(|x| !x.text.words.contains("{countdown}"));
    let list = col().key("quick-templates").w(left).min_h(0.0).pl(sp::S2).scroll(ScrollSpec::default()).children(ready.enumerate().map(|(i, x)| template(s, i, x)));
    let words = col()
        .grow(1.0)
        .shrink()
        .flex_basis(0.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(sp::S2)
        .child(row().h(28.0).items_center().child(text("Words").font(ty::BASE_STRONG).color(t.ink)))
        .child(
            col().key("quick-words-box").grow(1.0).min_h(0.0).padding(sp::S4).radius(r::MD).fill(t.well).scroll(ScrollSpec::default()).child(
                text_input(&s.songs.quick.words, ty::BASE)
                    .key(TEXT_KEY)
                    .label("Words")
                    .placeholder("What the screen should say", t.mute)
                    .color(t.ink)
                    .return_inserts_newline(true)
                    .min_h(160.0)
                    .on_edit(|s: &mut AppState| &mut s.songs.quick.words),
            ),
        )
        .child(row().h(28.0).gap(sp::S2).items_center().child(text("Caption").font(ty::BASE_STRONG).color(t.ink)).child(text("Smaller words underneath, if you want them").font(ty::META).color(t.mute)))
        .child(field("quick-caption", "Caption", &s.songs.quick.caption, "", |s| &mut s.songs.quick.caption, |_, tx| tx.blur()))
        .child(row().pt(sp::S2).gap(sp::S3).items_center().child(small("quick-keep", "Keep for next time").on_press(songs::keep_template)).child(note("Adds these words to the list on the left.").shrink()));
    zone("quick-text").grow(1.0).child(header).child(row().grow(1.0).min_h(0.0).pr(sp::S4).pb(sp::S4).gap(sp::S4).child(list).child(words))
}

fn template(s: &AppState, i: usize, x: &Template) -> El {
    let t = &*NAVE;
    let key = x.id.map_or_else(|| format!("quick-{i}"), |id| format!("quick-own-{id}"));
    let hovered = s.ui.hovered.as_deref() == Some(key.as_str());
    let mut line = row()
        .key(key.clone())
        .role("listitem")
        .label(x.name.clone())
        .px(sp::S2)
        .min_h(36.0)
        .radius(r::MD)
        .items_center()
        .hover_fill(t.zone2)
        .child(text(x.name.clone()).font(ty::BASE_STRONG).color(t.ink).grow(1.0).shrink().truncate());
    if let Some(id) = x.id.filter(|_| hovered) {
        line = line.child(button(None, Some(&icons::X), Variant::Quiet, Size::Small).key(format!("{key}-remove")).label("Remove from the list").help("Remove from the list").on_press(move |s: &mut AppState| songs::forget_template(s, id)));
    }
    let x = x.clone();
    line.on_press(move |s: &mut AppState| songs::use_template(s, &x)).on_hover_change(move |s: &mut AppState, on: bool, _: &mut rune::Tx| set_hover(s, &key, on))
}
