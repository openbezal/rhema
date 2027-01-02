//! Desk building blocks (08 §5, §10): zones, zone headers, buttons, switches, monitors.

use std::f32::consts::PI;

use rune::tok::TextStyle;
use rune::{Color, El, Icon, Shadow, col, el, icon, row, text};

use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// `raise` fill with the 1 px highlight and drop.
    Neutral,
    /// Transparent, `soft` label; `well` on hover.
    Quiet,
    /// Sapphire→violet gradient, `primaryInk` label.
    Primary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Regular,
    Small,
}

/// A button: label and/or 16 px icon. Callers add `.key`, `.on_press` and `.help`.
pub fn button(
    label: Option<&str>,
    glyph: Option<&'static Icon>,
    variant: Variant,
    size: Size,
) -> El {
    let t = &*NAVE;
    let (height, pad, radius, font) = match size {
        Size::Regular => (h::BUTTON, 13.0, r::MD, ty::BASE_MEDIUM),
        Size::Small => (h::BUTTON_SMALL, 10.0, r::SM, ty::SMALL_BUTTON),
    };
    let font = if variant == Variant::Primary {
        TextStyle {
            weight: 600.0,
            ..font
        }
    } else {
        font
    };
    let (fill, fg) = match variant {
        Variant::Neutral => (t.raise, t.ink),
        Variant::Quiet => (Color::TRANSPARENT, t.soft),
        Variant::Primary => (t.primary_from, t.primary_ink),
    };
    let mut b = row()
        .h(height)
        .items_center()
        .gap(7.0)
        .radius(radius)
        .fill(fill)
        .hover_group()
        .focusable(true);
    b = match label {
        Some(_) => b.px(pad),
        None => b.w(height).justify_center(),
    };
    b = match variant {
        Variant::Neutral => b
            .hover_fill(t.hover)
            .box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 0.0,
                spread: 0.0,
                color: t.highlight,
                inset: true,
            })
            .box_shadow(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: t.drop,
                inset: false,
            }),
        Variant::Quiet => b.hover_fill(t.well),
        Variant::Primary => b
            .linear_gradient(PI * 0.75, [(0.0, t.primary_from), (1.0, t.primary_to)])
            .hover(t.pressed),
    };
    let quiet = variant == Variant::Quiet;
    if let Some(g) = glyph {
        let mut i = icon(g, sp::ICON).color(fg);
        if quiet {
            i = i.group_color(t.ink);
        }
        b = b.child(i);
    }
    if let Some(l) = label {
        let mut tx = text(l.to_owned()).font(font).color(fg);
        if quiet {
            tx = tx.group_color(t.ink);
        }
        b = b.child(tx).label(l.to_owned());
    }
    b
}

/// Disabled look: 40 % content, no pointer (08 §5.1).
pub fn disabled(b: El) -> El {
    b.opacity(0.4).inert().disabled(true)
}

/// A zone: `zone` fill, 16 radius, no border (UI-02).
pub fn zone(key: &str) -> El {
    col()
        .key(key.to_owned())
        .fill(NAVE.zone)
        .radius(r::ZONE)
        .clip_rounded(r::ZONE)
        .min_h(0.0)
        .min_w(0.0)
}

/// Zone header: 48 tall, title at the 16 px inset, right padding 6 (UI-03).
/// An empty `title` leaves its place to whatever is added next.
pub fn zone_header(title: &str, count: Option<usize>) -> El {
    let t = &*NAVE;
    let mut hd = row()
        .h(sp::ZONE_HEADER)
        .items_center()
        .gap(sp::S2)
        .pl(sp::S4)
        .pr(6.0);
    if !title.is_empty() {
        hd = hd.child(
            text(title.to_owned())
                .font(ty::ZONE_TITLE)
                .color(t.ink)
                .role("heading"),
        );
    }
    if let Some(n) = count.filter(|n| *n > 0) {
        hd = hd.child(text(n.to_string()).font(ty::BASE_MEDIUM).color(t.mute));
    }
    hd
}

/// Muted sub text at the right of a header (12 px, 10 px clear of the edge).
pub fn header_sub(s: impl Into<String>) -> El {
    text(s.into())
        .font(ty::META)
        .color(NAVE.mute)
        .pr(10.0)
        .truncate()
}

/// Leaves a screen that stands in for the desk: a bare ×, always at the top right of the window.
pub fn close_button(key: &'static str) -> El {
    button(None, Some(&icons::X), Variant::Quiet, Size::Small).key(key).label("Close").hover_fill(NAVE.hover).ml(sp::S2).mr(-6.0).help("Close (Esc)")
}

pub fn grow() -> El {
    el().grow(1.0)
}

/// A flat switch, `accent` when on (never `live`), with its label (08 §10 Switch).
pub fn switch(key: &str, label: &str, on: bool) -> El {
    let t = &*NAVE;
    let knob = el()
        .size(12.0, 12.0)
        .radius(6.0)
        .fill(if on { t.accent_ink } else { t.soft })
        .absolute(if on { 14.0 } else { 2.0 }, 2.0);
    let track = el()
        .size(28.0, 16.0)
        .radius(8.0)
        .fill(if on { t.accent } else { t.well })
        .child(knob);
    row()
        .key(key.to_owned())
        .role("switch")
        .label(label.to_owned())
        .checked(on)
        .focusable(true)
        .h(h::BUTTON_SMALL)
        .px(6.0)
        .radius(r::SM)
        .items_center()
        .gap(6.0)
        .hover_fill(t.well)
        .child(
            text(label.to_owned())
                .font(ty::META)
                .color(if on { t.ink } else { t.mute }),
        )
        .child(track)
}

/// A row of choices, one of them on (08 §10 Segmented). `pick(i)` runs when one is pressed.
pub fn segments(key: &str, label: &str, options: &[&str], on: Option<usize>, pick: impl Fn(&mut crate::AppState, usize) + Clone + 'static) -> El {
    let t = &*NAVE;
    row().key(key.to_owned()).role("radiogroup").label(label.to_owned()).padding(3.0).gap(2.0).radius(r::MD).fill(t.well).children(options.iter().enumerate().map(|(i, name)| {
        let chosen = on == Some(i);
        let pick = pick.clone();
        let item = row()
            .key(format!("{key}-{i}"))
            .role("radio")
            .label((*name).to_owned())
            .checked(chosen)
            .focusable(true)
            .h(h::SEGMENT)
            .grow(1.0)
            .flex_basis(0.0)
            .px(sp::S2)
            .radius(r::SM)
            .items_center()
            .justify_center()
            .hover_group()
            .child(text((*name).to_owned()).font(ty::SMALL_BUTTON).color(if chosen { t.ink } else { t.mute }).group_color(if chosen { t.ink } else { t.soft }))
            .on_press(move |s: &mut crate::AppState| pick(s, i));
        if chosen { item.fill(t.chosen) } else { item }
    }))
}

/// A shadowed list of choices under a header button.
pub fn menu(key: &str) -> El {
    let t = &*NAVE;
    col().key(key.to_owned()).role("menu").padding(6.0).gap(2.0).radius(r::MD).fill(t.raise).box_shadow(Shadow { x: 0.0, y: 8.0, blur: 24.0, spread: 0.0, color: t.drop, inset: false })
}

/// One choice in a list or menu: a check when on, a name, and an optional muted note.
pub fn choice(key: String, role: &'static str, label: &str, note: Option<String>, on: bool) -> El {
    let t = &*NAVE;
    let mut item = row()
        .key(key)
        .role(role)
        .label(label.to_owned())
        .checked(on)
        .focusable(true)
        .h(h::BUTTON_SMALL + 4.0)
        .px(sp::S2)
        .gap(sp::S2)
        .radius(r::SM)
        .items_center()
        .hover_fill(t.well)
        .child(el().w(sp::ICON).child(if on { icon(&crate::icons::CHECK, sp::ICON).color(t.accent) } else { el() }))
        .child(text(label.to_owned()).font(ty::BASE_MEDIUM).color(t.ink).shrink().truncate());
    if let Some(n) = note {
        item = item.child(grow()).child(text(n).font(ty::META).color(t.mute).truncate());
    }
    item
}

/// A dot, `d` points across.
pub fn dot(d: f32, c: Color) -> El {
    el().size(d, d).radius(d / 2.0).fill(c)
}

/// The end of a search field: × while there is something to clear, otherwise its shortcut. Both take
/// the same room, so the words typed never move.
pub fn field_end(key: &'static str, filled: bool, shortcut: &'static str, clear: impl Fn(&mut AppState, &mut rune::Tx) + 'static) -> El {
    let t = &*NAVE;
    let end = row().h(24.0).min_w(24.0).items_center().justify_center();
    if !filled {
        return end.child(text(shortcut).font(ty::META).color(t.mute));
    }
    end.key(key)
        .role("button")
        .label("Clear search")
        .help("Clear search (Esc)")
        .radius(r::SM)
        .hover_group()
        .hover_fill(t.hover)
        .child(icon(&icons::X, sp::ICON).color(t.soft).group_color(t.ink))
        .on_press(clear)
}
