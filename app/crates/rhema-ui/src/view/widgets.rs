//! Desk building blocks (08 §5, §10): zones, zone headers, buttons, switches, monitors.

use std::f32::consts::PI;

use rune::tok::TextStyle;
use rune::{Color, El, Icon, Shadow, col, el, icon, row, text};

use crate::theme::{NAVE, h, r, sp, ty};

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

/// A dot, `d` points across.
pub fn dot(d: f32, c: Color) -> El {
    el().size(d, d).radius(d / 2.0).fill(c)
}

/// The `screen` placeholder background: three soft radials over the base (08 §1 `screen`).
pub fn screen_bg(w: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let layer = |cx: f32, cy: f32, rx: f32, ry: f32, c: Color, stop: f32| {
        el().absolute(0.0, 0.0).size(w, hgt).radial_gradient(
            [cx, cy],
            [rx, ry],
            [(0.0, c), (stop, c.alpha(0.0))],
        )
    };
    el().absolute(0.0, 0.0)
        .size(w, hgt)
        .fill(t.screen_base)
        .child(layer(
            0.5,
            1.0,
            w * 0.8 * 0.7,
            hgt * 0.7 * 0.7,
            t.screen_green,
            1.0,
        ))
        .child(layer(
            0.2,
            0.1,
            w * 0.9 * 0.6,
            hgt * 0.8 * 0.6,
            t.screen_rose,
            1.0,
        ))
        .child(layer(
            0.85,
            0.2,
            w * 0.9 * 0.6,
            hgt * 0.8 * 0.6,
            t.screen_blue,
            1.0,
        ))
        .inert()
}
