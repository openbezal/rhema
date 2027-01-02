//! The floating panels: New theme, fonts and the colour picker.

use std::sync::LazyLock;

use rhema_program::Theme;
use rhema_program::fonts::{BUNDLED, DEFAULT};
use rhema_program::theme::Rgba;
use rune::tok::Family;
use rune::{Align, Color, Cursor, Drag, El, Phase, ScrollSpec, Shadow, Side, Tx, col, el, icon, row, text};

use super::color::{from_hsv, hex};
use super::state::{Builder, ColorField, Menu, TextPart, stops};
use super::{color, edit_draft, fields, gallery};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

/// Fonts installed on this computer, read once: listing them opens every font.
static INSTALLED: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut names: Vec<String> = rune::text::installed_families()
        .iter()
        .map(|f| f.name().to_owned())
        .filter(|n| !n.starts_with('.') && !BUNDLED.iter().any(|b| b.0 == n))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
});

pub(super) fn view(s: &AppState, hgt: f32) -> Option<El> {
    let (anchor, side, body) = match (s.themes.menu.as_ref()?, &s.themes.builder) {
        (Menu::New, _) => ("theme-new".to_owned(), Side::Bottom, gallery::new_menu()),
        (Menu::Font(p), Some(b)) => (format!("font-{}", p.key()), Side::Bottom, fonts(b, *p, hgt)),
        (Menu::Color { target, hsv }, Some(b)) => (target.key(), Side::Left, picker(b, *target, *hsv)),
        _ => return None,
    };
    let t = &*NAVE;
    let gap = if side == Side::Left { LABEL_CLEAR } else { sp::S1 };
    let card = body
        .key("theme-popover")
        .radius(r::LG)
        .fill(t.raise)
        .border(1.0, t.line)
        .box_shadow(Shadow { x: 0.0, y: 8.0, blur: 24.0, spread: 0.0, color: t.scrim, inset: false })
        .anchored(anchor, side, if side == Side::Left { Align::Start } else { Align::End }, gap)
        .modal(true, |s: &mut AppState| {
            fields::commit(s);
            s.themes.menu = None;
        });
    Some(card)
}

/// From a colour's button to clear of the panel's edge, past its label.
const LABEL_CLEAR: f32 = 96.0 + sp::S2 + sp::S4 + sp::S2;

fn fonts(b: &Builder, p: TextPart, hgt: f32) -> El {
    let t = &*NAVE;
    let now = p.get(b.draft()).family;
    let item = |name: String, about: Option<&str>| {
        let on = now.as_deref().unwrap_or(DEFAULT) == name;
        let family = Family::intern(&name);
        let pick = (name != DEFAULT).then(|| name.clone());
        let mut it = row()
            .key(format!("font-pick-{name}"))
            .role("menuitemradio")
            .checked(on)
            .label(name.clone())
            .focusable(true)
            .min_h(h::STATE_ITEM)
            .py(sp::S1)
            .px(sp::S2)
            .gap(sp::S2)
            .radius(r::SM)
            .items_center()
            .hover_fill(t.hover);
        let mut words = col().grow(1.0).min_w(0.0).child(text(name).font(ty::ZONE_TITLE.lh(20.0).family(family)).color(t.ink).truncate());
        if let Some(a) = about {
            words = words.child(text(a.to_owned()).font(ty::META).color(t.mute));
        }
        it = it.child(words);
        if on {
            it = it.child(icon(&icons::CHECK, sp::ICON).color(t.accent));
        }
        it.on_press(move |s: &mut AppState| {
            s.themes.menu = None;
            edit_draft(s, "", |t| p.edit(t, |s| s.family = pick.clone()));
        })
    };
    let head = |s: &str| text(s.to_owned()).font(ty::META_STRONG).color(t.mute).px(sp::S2).pt(sp::S2).pb(sp::S1);
    col()
        .role("menu")
        .label("Fonts")
        .w(248.0)
        .max_h((hgt * 0.5).min(440.0))
        .padding(6.0)
        .scroll(ScrollSpec::default())
        .child(head("Comes with Rhema"))
        .children(BUNDLED.iter().map(|(n, about)| item((*n).to_owned(), Some(about))))
        .child(head("On this computer only"))
        .children(INSTALLED.iter().map(|n| item(n.clone(), None)))
}

const SQUARE: (f32, f32) = (224.0, 144.0);

fn picker(b: &Builder, field: ColorField, hsv: [f32; 3]) -> El {
    let t = &*NAVE;
    let hue_color = from_hsv([hsv[0], 1.0, 1.0], 255).to_color();
    let group = format!("{}-pick", field.key());
    let ring = |x: f32, y: f32| {
        el().absolute(x - 7.0, y - 7.0).size(14.0, 14.0).radius(7.0).border(2.0, Color::WHITE).outline(1.0, 0.0, t.guide_edge).inert()
    };
    // The marks may sit on the edge, so they are kept inside by a half-ring inset.
    let (w, hh) = SQUARE;
    let inset = |v: f32, len: f32| 7.0 + v * (len - 14.0);
    let from = |p: f32, len: f32| ((p - 7.0) / (len - 14.0)).clamp(0.0, 1.0);
    let g = group.clone();
    let square = el()
        .key("color-square")
        .label("Shade")
        .size(w, hh)
        .radius(r::SM)
        .clip_rounded(r::SM)
        .fill(hue_color)
        .cursor(Cursor::Crosshair)
        .instant_changes()
        .child(el().absolute(0.0, 0.0).size(w, hh).linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, Color::WHITE), (1.0, Color::WHITE.alpha(0.0))]).inert())
        .child(el().absolute(0.0, 0.0).size(w, hh).linear_gradient(std::f32::consts::PI, [(0.0, Color::BLACK.alpha(0.0)), (1.0, Color::BLACK)]).inert())
        .child(ring(inset(hsv[1], w), inset(1.0 - hsv[2], hh)))
        .on_drag(move |s: &mut AppState, d: &mut Drag, _: &mut Tx| {
            let (sat, val) = (from(d.x, w), 1.0 - from(d.y, hh));
            pick(s, field, &g, d.phase == Phase::Up, |c| [c[0], sat, val]);
        });
    let g = group;
    let rainbow: Vec<(f32, Color)> = (0..=6).map(|i| (i as f32 / 6.0, from_hsv([i as f32 * 60.0, 1.0, 1.0], 255).to_color())).collect();
    let hue = el()
        .key("color-hue")
        .label("Hue")
        .size(w, 14.0)
        .radius(7.0)
        .linear_gradient(std::f32::consts::FRAC_PI_2, rainbow)
        .cursor(Cursor::Pointer)
        .instant_changes()
        .child(ring(inset(hsv[0] / 360.0, w), 7.0))
        .on_drag(move |s: &mut AppState, d: &mut Drag, _: &mut Tx| {
            let hue = from(d.x, w) * 359.9;
            pick(s, field, &g, d.phase == Phase::Up, |c| [hue, c[1], c[2]]);
        });
    let used = colors_in(b.draft());
    let swatches = row().gap(sp::S2).flex_wrap().children(used.into_iter().take(8).map(|c| {
        row()
            .key(format!("color-used-{}", hex(c)))
            .role("button")
            .label(format!("Use {}", hex(c)))
            .focusable(true)
            .radius(r::XS)
            .child(fields::swatch(c.to_color(), false, 21.0))
            .on_press(move |s: &mut AppState| {
                let alpha = s.themes.builder.as_ref().and_then(|b| field.get(b.draft())).map_or(255, |c| c.0[3]);
                edit_draft(s, "", |t| field.set(t, Rgba([c.0[0], c.0[1], c.0[2], alpha])));
                if let Some(Menu::Color { hsv, .. }) = &mut s.themes.menu {
                    *hsv = color::to_hsv(c, *hsv);
                }
            })
    }));
    col()
        .role("dialog")
        .label("Colour")
        .w(SQUARE.0 + 2.0 * sp::S3)
        .padding(sp::S3)
        .gap(sp::S3)
        .child(square)
        .child(hue)
        .child(fields::alpha_row(b, field))
        .child(row().h(h::BUTTON_SMALL).gap(sp::S2).items_center().child(text("Code").font(ty::META).color(t.soft).w(36.0)).child(fields::hex_box(b, field, SQUARE.0 - 36.0 - sp::S2)))
        .child(col().gap(6.0).child(text("In this theme").font(ty::META).color(t.mute)).child(swatches))
}

fn pick(s: &mut AppState, field: ColorField, group: &str, done: bool, f: impl FnOnce([f32; 3]) -> [f32; 3]) {
    fields::commit(s);
    let Some(Menu::Color { hsv, .. }) = &mut s.themes.menu else { return };
    *hsv = f(*hsv);
    let now = *hsv;
    edit_draft(s, group, |t| {
        let alpha = field.get(t).map_or(255, |c| c.0[3]);
        field.set(t, from_hsv(now, alpha));
    });
    if done && let Some(b) = &mut s.themes.builder {
        b.end_group();
    }
}

/// The colours the theme already uses, so parts can match.
fn colors_in(t: &Theme) -> Vec<Rgba> {
    let mut out: Vec<Rgba> = Vec::new();
    let all = [Some(t.primary.color), Some(t.reference.color), Some(t.secondary_spec().color), t.plate.map(|p| p.color), t.reference_plate.map(|p| p.color), Some(t.background.base_color()).filter(|c| c.0[3] > 0)];
    for c in all.into_iter().flatten().chain(stops(&t.background).into_iter().flatten().map(|s| s.1)).chain([Rgba::WHITE, Rgba::BLACK]) {
        let solid = Rgba([c.0[0], c.0[1], c.0[2], 255]);
        if !out.contains(&solid) {
            out.push(solid);
        }
    }
    out
}
