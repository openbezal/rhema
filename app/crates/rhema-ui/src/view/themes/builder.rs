//! The builder: the canvas with its name bar, tool bar and sample strip, beside the panel.

use rune::{El, Tx, col, el, icon, row, text, text_input};

use super::super::widgets::{Size, Variant, button, disabled, grow, switch, zone};
use super::picture::thumb;
use super::sample::{FRAME, Sample};
use super::state::{Builder, Then};
use super::{canvas, fields, leave, panel, save};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

const TOOLS: f32 = 40.0;
const CAPTION: f32 = 24.0;

/// The panel's width in a window `w` wide.
fn panel_w(w: f32) -> f32 {
    ((w - 1280.0) / 40.0 + 344.0).clamp(344.0, 360.0).round()
}

/// Viewport of the canvas and width of a sample tile, for the left zone.
fn sizes(inner: f32, body_h: f32) -> ((f32, f32), f32) {
    let n = Sample::ALL.len() as f32;
    let tile = (inner - (n - 1.0) * sp::S2) / n;
    let strip = tile * FRAME.1 / FRAME.0 + CAPTION + sp::S2;
    let free = body_h - sp::ZONE_HEADER - TOOLS - strip;
    ((inner, (inner * FRAME.1 / FRAME.0).min(free).max(120.0)), tile)
}

pub(super) fn view(s: &AppState, b: &Builder, w: f32, body_h: f32) -> El {
    let side = panel_w(w);
    let left = w - 3.0 * sp::S2 - side;
    let inner = left - 2.0 * sp::S4;
    let (size, tile) = sizes(inner, body_h);
    let stage = zone("theme-canvas")
        .w(left)
        .h(body_h)
        .child(name_bar(b))
        .child(row().px(sp::S4).child(canvas::view(s, b, size)))
        .child(tools(b, size))
        .child(row().px(sp::S4).gap(sp::S2).children(Sample::ALL.map(|x| sample_tile(s, b, x, tile))));
    row().key("theme-builder").px(sp::S2).pb(sp::S2).gap(sp::S2).child(stage).child(panel::view(s, b, side, body_h))
}

fn name_bar(b: &Builder) -> El {
    let t = &*NAVE;
    let dirty = b.is_dirty();
    let status = if b.is_new || b.copy_of.is_some() {
        "Not saved yet"
    } else if dirty {
        "Unsaved changes"
    } else {
        "Saved"
    };
    let undo = |glyph, key: &'static str, label: &'static str, on: bool, redo: bool| {
        let it = button(None, Some(glyph), Variant::Quiet, Size::Small).key(key).label(label).help(label).on_press(move |s: &mut AppState, tx: &mut Tx| {
            if let Some(b) = &mut s.themes.builder {
                if redo { b.redo() } else { b.undo() }
                tx.instant();
            }
        });
        if on { it } else { disabled(it) }
    };
    let save_btn = button(Some("Save"), None, Variant::Primary, Size::Small).key("theme-save").help(concat!("Save, and update the outputs that use this theme (", crate::keymap::cmd!("S"), ")")).on_press(|s: &mut AppState| {
        save(s);
    });
    let discard = button(Some("Discard changes"), None, Variant::Quiet, Size::Small).key("theme-discard").on_press(|s: &mut AppState| {
        s.themes.menu = None;
        if let Some(b) = &mut s.themes.builder {
            b.field = None;
            b.discard();
        }
    });
    row()
        .h(sp::ZONE_HEADER)
        .pl(6.0)
        .pr(sp::S4)
        .gap(sp::S1)
        .items_center()
        .child(
            button(Some("Themes"), Some(&icons::LEFT), Variant::Quiet, Size::Small)
                .key("theme-back")
                .help("Back to all themes (Esc)")
                .on_press(|s: &mut AppState| {
                    fields::commit(s);
                    leave(s, Then::Gallery);
                }),
        )
        .child(el().size(1.0, 16.0).fill(t.meter_off))
        .child(
            row().w(260.0).h(h::BUTTON_SMALL).px(sp::S2).radius(r::SM).items_center().hover_fill(t.well).child(
                text_input(&b.name, ty::ZONE_TITLE)
                    .key("theme-name")
                    .label("Theme name")
                    .single_line()
                    .placeholder("Name this theme", t.mute)
                    .color(t.ink)
                    .grow(1.0)
                    .on_edit_opt(|s: &mut AppState| s.themes.builder.as_mut().map(|b| &mut b.name))
                    .on_submit(|_: &mut AppState, tx: &mut Tx| tx.blur()),
            ),
        )
        .child(grow())
        .child(text(status).key("theme-status").font(ty::META).color(if dirty || b.is_new || b.copy_of.is_some() { t.warn } else { t.mute }).mr(sp::S2))
        .child(undo(&icons::UNDO, "theme-undo", concat!("Undo (", crate::keymap::cmd!("Z"), ")"), b.can_undo(), false))
        .child(undo(&icons::REDO, "theme-redo", concat!("Redo (", crate::keymap::shift_cmd!("Z"), ")"), b.can_redo(), true))
        .child(if dirty { discard } else { disabled(discard) })
        .child(if dirty || b.is_new || b.copy_of.is_some() { save_btn } else { disabled(save_btn) })
}

fn tools(b: &Builder, size: (f32, f32)) -> El {
    let t = &*NAVE;
    let (_, pages) = b.sample.scene(b.draft(), b.page, None);
    let page = b.page.min(pages - 1);
    let mut bar = row().h(TOOLS).px(sp::S4 - 6.0).gap(sp::S1).items_center();
    if pages > 1 {
        let step = |glyph, key: &'static str, label: &'static str, on: bool, to: usize| {
            let it = button(None, Some(glyph), Variant::Quiet, Size::Small).key(key).label(label).on_press(move |s: &mut AppState| {
                if let Some(b) = &mut s.themes.builder {
                    b.page = to;
                }
            });
            if on { it } else { disabled(it) }
        };
        bar = bar
            .child(step(&icons::LEFT, "sample-page-prev", "Previous part", page > 0, page.saturating_sub(1)))
            .child(text(format!("Part {} of {pages}", page + 1)).font(ty::META).color(t.soft))
            .child(step(&icons::RIGHT, "sample-page-next", "Next part", page + 1 < pages, page + 1));
    }
    let zoom = |glyph_text: &'static str, key: &'static str, label: &'static str, by: f32| {
        button(Some(glyph_text), None, Variant::Quiet, Size::Small).key(key).label(label).on_press(move |s: &mut AppState| canvas::step_zoom(s, size, by))
    };
    let now = b.zoom.unwrap_or_else(|| canvas::fit(size));
    bar.child(grow())
        .child(switch("theme-safe", "Safe edges", b.show_safe).on_press(|s: &mut AppState| {
            if let Some(b) = &mut s.themes.builder {
                b.show_safe = !b.show_safe;
            }
        }))
        .child(switch("theme-snap", "Snap", b.snap).help(if cfg!(target_os = "macos") { "Line parts up with each other as you drag. Hold ⌘ to place freely" } else { "Line parts up with each other as you drag. Hold Ctrl to place freely" }).on_press(|s: &mut AppState| {
            if let Some(b) = &mut s.themes.builder {
                b.snap = !b.snap;
            }
        }))
        .child(el().size(1.0, 16.0).fill(t.meter_off).mx(sp::S1))
        .child(zoom("−", "zoom-out", "Zoom out", 1.0 / 1.25))
        .child(row().w(40.0).justify_center().child(text(format!("{}%", (now * 100.0).round())).key("zoom-value").font(ty::META).color(t.soft)))
        .child(zoom("+", "zoom-in", "Zoom in", 1.25))
        .child({
            let fit = button(Some("Fit"), None, Variant::Quiet, Size::Small).key("zoom-fit").help("Show the whole picture").on_press(|s: &mut AppState| {
                if let Some(b) = &mut s.themes.builder {
                    b.zoom = None;
                    b.pan = [0.0; 2];
                }
            });
            if b.zoom.is_some() { fit } else { disabled(fit) }
        })
}

/// The draft with one kind of text, live as it is edited; pressing it shows it on the canvas.
fn sample_tile(s: &AppState, b: &Builder, x: Sample, w: f32) -> El {
    let t = &*NAVE;
    let on = b.sample == x;
    let mut pic = el().w(w).h(w * FRAME.1 / FRAME.0).radius(r::SM).child(thumb(s, format!("sample-pic-{}", x.key()), b.draft(), b.version, x, w, r::SM));
    if on {
        pic = pic.outline(2.0, 0.0, t.accent);
    }
    let mut caption = row().h(CAPTION).gap(sp::S1).items_center().child(text(x.caption(b.draft())).font(ty::META).color(if on { t.ink } else { t.mute }).group_color(t.ink));
    if on {
        caption = caption.child(icon(&icons::CHECK, 12.0).color(t.accent));
    }
    col()
        .key(format!("sample-{}", x.key()))
        .role("radio")
        .checked(on)
        .label(format!("Show sample: {}", x.label()))
        .focusable(true)
        .w(w)
        .radius(r::SM)
        .hover_group()
        .child(pic)
        .child(caption)
        .on_press(move |s: &mut AppState| {
            fields::commit(s);
            if let Some(b) = &mut s.themes.builder {
                b.sample = x;
                b.page = 0;
                b.guides.clear();
                b.drag = None;
            }
        })
}
