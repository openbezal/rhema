//! The first-time screen: one bar, nothing to choose, and a button that never makes anyone wait.

use rune::{El, col, el, icon, row, text};

use super::widgets::{Size, Variant, button, dot};
use crate::setup::{self, Amount, Part, SetupUi, Stage};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, icons};

const WIDTH: f32 = 480.0;

pub fn mb(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

/// A bar of `w` points filled as far as `a` is.
pub fn bar(a: Amount, w: f32) -> El {
    let t = &*NAVE;
    let part = if a.all == 0 { 0.0 } else { (a.have as f32 / a.all as f32).min(1.0) };
    row()
        .key("setup-bar")
        .role("progressbar")
        .label(format!("{} percent", (part * 100.0) as u32))
        .size(w, 6.0)
        .radius(3.0)
        .fill(t.well)
        .child(el().size((w * part).max(if part > 0.0 { 6.0 } else { 0.0 }), 6.0).radius(3.0).fill(t.accent))
}

/// What is going on, in a few words.
pub fn line(u: &SetupUi) -> String {
    let a = u.total();
    match &u.stage {
        Stage::Off | Stage::Rest => "Everything is on this computer.".into(),
        Stage::Looking => "Looking for the latest files\u{2026}".into(),
        Stage::Getting(_) => format!("{} of {} MB", mb(a.have), mb(a.all)),
        Stage::Preparing => "Getting your Bibles ready to search\u{2026}".into(),
        Stage::Offline => "No internet. Rhema carries on by itself when it is back.".into(),
        Stage::Failed(why) => why.clone(),
    }
}

fn part(u: &SetupUi, n: usize, which: Part, name: &str, about: &str) -> El {
    let t = &*NAVE;
    let a = u.parts[n];
    let making = which == Part::Bibles && u.stage == Stage::Preparing;
    let done = u.stage == Stage::Rest || (a.all > 0 && a.have >= a.all && !making);
    let mark = if done {
        icon(&icons::CHECK, 18.0).color(t.ok)
    } else {
        dot(8.0, if making || u.stage == Stage::Getting(which) { t.accent } else { t.mute })
    };
    row()
        .key(name.to_owned())
        .gap(sp::S4)
        .items_center()
        .child(row().size(18.0, 18.0).items_center().justify_center().child(mark))
        .child(
            col()
                .gap(2.0)
                .child(text(name.to_owned()).font(ty::BASE_MEDIUM).color(t.ink))
                .child(text(about.to_owned()).font(ty::META).color(t.mute)),
        )
}

pub fn screen(s: &AppState) -> El {
    let t = &*NAVE;
    let u = &s.setup;
    let ready = u.stage == Stage::Rest;
    let inner = WIDTH - 2.0 * sp::S5;
    let has_hymnals = u.parts[1].all > 0;
    let mut parts = col().gap(sp::S4).child(part(u, 0, Part::Bibles, "Bibles", "English, Yoruba, Hausa, Igbo, Spanish and Portuguese"));
    if has_hymnals {
        parts = parts.child(part(u, 1, Part::Hymnals, "Hymnals", "Ready to search by number or words"));
    }
    parts = parts.child(part(u, 2, Part::Suggestions, "Verse suggestions", "Finds a verse even when it is said in other words"));
    let mut card = col()
        .key("setup")
        .role("dialog")
        .label("Setting up Rhema")
        .modal_trap()
        .w(WIDTH)
        .padding(sp::S5)
        .gap(sp::S5)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(
            col()
                .gap(sp::S2)
                .child(text(if ready { "Rhema is ready" } else { "Setting up Rhema" }).font(ty::ZONE_TITLE).color(t.ink).role("heading"))
                .child(
                    text(if ready {
                        "Bibles, hymnals and verse suggestions are on this computer now. Only live listening needs the internet."
                    } else {
                        "This happens once. You can start now with the King James Version; the rest arrives while you work."
                    })
                    .font(ty::BASE)
                    .color(t.soft)
                    .wrap(),
                ),
        )
        .child(parts);
    if !ready {
        card = card.child(col().gap(sp::S2).child(bar(u.total(), inner)).child(text(line(u)).font(ty::META).color(t.soft).wrap()));
    }
    let card = card.child(button(Some("Start using Rhema"), None, Variant::Primary, Size::Regular).key("setup-start").justify_center().on_press(setup::close));
    col().key("setup-screen").absolute(0.0, 0.0).w_full().h_full().fill(t.bg).items_center().justify_center().child(card)
}
