//! Every keyboard shortcut, on one page.

use rune::{El, col, row, text};

use super::super::widgets::{zone, zone_header};
use super::parts::{body, half, note};
use crate::keymap::{BUILDER, GROUPS};
use crate::theme::{NAVE, r, sp, ty};

/// Room for the keys: off a Mac they are spelled out ("Ctrl+Shift+Z").
const KEYS: f32 = if cfg!(target_os = "macos") { 120.0 } else { 140.0 };

type Group = (&'static str, &'static [(&'static str, &'static str)]);

pub fn view(room: f32, hgt: f32) -> El {
    let w = half(room);
    let column = |key: &str, title: &str, groups: Vec<Group>, about: &[&str]| {
        zone(key).w(w).h(hgt).child(zone_header(title, None)).child(
            body(&format!("{key}-list"))
                .children(groups.into_iter().map(group))
                .children(about.iter().copied().map(note)),
        )
    };
    let [screen, preview, songs, listening, rhema] = GROUPS;
    row()
        .gap(sp::S2)
        .child(column(
            "shortcuts-service",
            "During the service",
            vec![screen, preview, listening],
            &[
                "Single keys work when no field is being typed in.",
                "In Settings and Themes only L, B and C change what is on screen.",
            ],
        ))
        .child(column(
            "shortcuts-rest",
            "Songs and the rest",
            vec![songs, rhema, BUILDER],
            &[],
        ))
}

fn group((title, keys): Group) -> El {
    let t = &*NAVE;
    super::parts::group(
        title,
        [col().children(keys.iter().map(|(k, what)| {
            row()
                .key(format!("shortcut-{title}-{k}"))
                .h(24.0)
                .gap(sp::S4)
                .items_center()
                .child(row().w(KEYS).gap(sp::S1).children(k.split("  ").map(cap)))
                .child(text(*what).font(ty::BASE).color(t.soft).truncate())
        }))],
    )
}

fn cap(k: &str) -> El {
    let t = &*NAVE;
    row()
        .h(20.0)
        .min_w(20.0)
        .px(6.0)
        .radius(r::XS)
        .items_center()
        .justify_center()
        .fill(t.raise)
        .child(text(k.to_owned()).font(ty::META_STRONG).color(t.ink))
}
