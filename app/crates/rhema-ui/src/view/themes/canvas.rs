//! The builder's canvas: the real rendered draft with its parts to drag, resize and line up.

use rhema_program::FracRect;
use rhema_program::theme::LayoutKind;
use rune::{Cursor, Drag, El, MagnifyEvent, Phase, Tx, WheelEvent, el};

use super::panel::{self, boxes_now};
use super::picture::{moving_image_of, picture};
use super::place::{Grip, Guide, Part, Snap, drag, rect_of};
use super::sample::{FRAME, Sample};
use super::state::{Builder, CanvasDrag};
use super::{edit_draft, fields};
use crate::AppState;
use crate::theme::NAVE;

const HANDLE: f32 = 9.0;
/// The area around a handle that takes the pointer.
const REACH: f32 = 18.0;
const SNAP_PT: f32 = 7.0;
/// Travel that makes a press a drag, so a click never nudges anything.
const SLOP: f32 = 3.0;
pub(super) const ZOOM: (f32, f32) = (0.1, 8.0);

/// Canvas width over the frame's that fits `(w, h)` points.
pub(super) fn fit((w, h): (f32, f32)) -> f32 {
    (w / FRAME.0).min(h / FRAME.1)
}

/// Where the frame is drawn in a viewport of `size`: its corner and scale.
fn camera(b: &Builder, size: (f32, f32)) -> ([f32; 2], f32) {
    let k = b.zoom.unwrap_or_else(|| fit(size));
    let (w, h) = (FRAME.0 * k, FRAME.1 * k);
    let place = |view: f32, len: f32, pan: f32| {
        if len <= view { (view - len) / 2.0 } else { ((view - len) / 2.0 + pan).clamp(view - len, 0.0) }
    };
    ([place(size.0, w, b.pan[0]), place(size.1, h, b.pan[1])], k)
}

/// Change the zoom to `k`, keeping the point under `at` still.
fn zoom_to(b: &mut Builder, size: (f32, f32), k: f32, at: (f32, f32)) {
    let (corner, old) = camera(b, size);
    let k = k.clamp(ZOOM.0, ZOOM.1);
    let keep = |c: f32, p: f32, view: f32, frame: f32| p - (p - c) * k / old - (view - frame * k) / 2.0;
    b.pan = [keep(corner[0], at.0, size.0, FRAME.0), keep(corner[1], at.1, size.1, FRAME.1)];
    b.zoom = Some(k);
    settle(b, size);
}

/// Forget pan beyond the edges, so scrolling back responds at once.
fn settle(b: &mut Builder, size: (f32, f32)) {
    let (corner, k) = camera(b, size);
    b.pan = [corner[0] - (size.0 - FRAME.0 * k) / 2.0, corner[1] - (size.1 - FRAME.1 * k) / 2.0];
}

pub(super) fn step_zoom(s: &mut AppState, size: (f32, f32), by: f32) {
    if let Some(b) = &mut s.themes.builder {
        let now = b.zoom.unwrap_or_else(|| fit(size));
        zoom_to(b, size, now * by, (size.0 / 2.0, size.1 / 2.0));
    }
}

pub(super) fn view(s: &AppState, b: &Builder, size: (f32, f32)) -> El {
    let t = &*NAVE;
    let ([ox, oy], k) = camera(b, size);
    let (w, h) = (FRAME.0 * k, FRAME.1 * k);
    let radius = if ox > 0.0 || oy > 0.0 { 0.0 } else { 6.0 };
    let (scene, _) = b.sample.scene(b.draft(), b.page, moving_image_of(s, b.draft()));
    let dual = b.sample.dual();
    let mut root = el()
        .key("canvas")
        .size(size.0, size.1)
        .radius(radius)
        .clip_rounded(radius)
        .instant_changes()
        .child(picture(&scene, w, 0.0).absolute(ox, oy))
        .on_press(|s: &mut AppState| {
            fields::commit(s);
            panel::select(s, Part::Background);
        })
        .on_wheel(move |s: &mut AppState, e: WheelEvent, _: &mut Tx| {
            let Some(b) = &mut s.themes.builder else { return false };
            if e.mods.cmd || e.mods.ctrl {
                let now = b.zoom.unwrap_or_else(|| fit(size));
                zoom_to(b, size, now * (e.dy / 200.0).exp(), (e.x, e.y));
            } else {
                b.pan = [b.pan[0] + e.dx, b.pan[1] + e.dy];
                settle(b, size);
            }
            true
        })
        .on_magnify(move |s: &mut AppState, e: MagnifyEvent, _: &mut Tx| {
            if let Some(b) = &mut s.themes.builder {
                let now = b.zoom.unwrap_or_else(|| fit(size));
                zoom_to(b, size, now * (1.0 + e.delta), (e.x, e.y));
            }
            true
        });

    let boxes = boxes_now(b, if dual { Part::Verse } else { b.part });
    let on_screen = |r: FracRect| [ox + r.x * w, oy + r.y * h, r.w * w, r.h * h];
    if b.show_safe {
        // The broadcast guides (OUT-85): 90 % for text, 93 % for anything that moves.
        for edge in [0.035, 0.05] {
            let [x, y, bw, bh] = on_screen(FracRect::new(edge, edge, 1.0 - 2.0 * edge, 1.0 - 2.0 * edge));
            root = root.child(el().absolute(x, y).size(bw, bh).border(1.0, t.ink.alpha(0.45)).inert());
        }
        let a = b.draft().safe_area;
        let [x, y, bw, bh] = on_screen(FracRect::new(a.left, a.top, 1.0 - a.left - a.right, 1.0 - a.top - a.bottom));
        root = root.child(el().absolute(x, y).size(bw, bh).border(1.0, t.guide.alpha(0.7)).border_dash(5.0, 4.0).inert());
    }

    // Bottom to top: the text box lies under what it holds.
    let shown: &[Part] = match b.sample {
        Sample::Empty => &[Part::TextBox],
        Sample::Two => &[Part::TextBox, Part::Verse, Part::Second, Part::Reference],
        _ => &[Part::TextBox, Part::Verse, Part::Reference],
    };
    for &p in shown {
        // An invisible box is only in the way unless it was picked in the list.
        if p == Part::TextBox && b.part != p && (b.draft().plate.is_none() || b.sample == Sample::Empty) {
            continue;
        }
        root = root.child(part_area(p, on_screen(rect_of(&boxes, p, dual)), (w, h), b.part == p));
    }
    for g in &b.guides {
        root = root.child(guide(*g, [ox, oy, w, h]));
    }
    if b.part.placeable() && shown.contains(&b.part) {
        for hnd in handles(b.part, on_screen(rect_of(&boxes, b.part, dual)), (w, h)) {
            root = root.child(hnd);
        }
    }
    root
}

fn part_area(p: Part, [x, y, w, h]: [f32; 4], frame: (f32, f32), selected: bool) -> El {
    let t = &*NAVE;
    let mut a = el()
        .key(format!("canvas-{}", p.key()))
        .label(format!("{} on the picture", p.label()))
        .absolute(x, y)
        .size(w, h)
        .cursor(Cursor::Move)
        .instant_changes();
    a = if selected { a.border(1.5, t.guide).outline(1.0, 0.0, t.guide_edge) } else { a.hover_border(t.guide.alpha(0.6)).border(1.0, rune::Color::TRANSPARENT) };
    a.on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| on_drag(s, d, tx, p, Grip::MOVE, frame))
}

fn guide(g: Guide, [ox, oy, w, h]: [f32; 4]) -> El {
    let t = &*NAVE;
    let line = el().fill(t.guide).outline(0.5, 0.0, t.guide_edge).inert();
    if g.vertical { line.absolute((ox + g.at * w - 0.5).round(), oy).size(1.0, h) } else { line.absolute(ox, (oy + g.at * h - 0.5).round()).size(w, 1.0) }
}

fn handles(p: Part, [x, y, w, h]: [f32; 4], frame: (f32, f32)) -> Vec<El> {
    let t = &*NAVE;
    let mut out = Vec::new();
    for (row, fy) in [(0u8, 0.0), (1, 0.5), (2, 1.0)] {
        for (cl, fx) in [(0u8, 0.0), (1, 0.5), (2, 1.0)] {
            // Middles only where there is room between the corners.
            if (row == 1 && cl == 1) || (row == 1 && h < 3.0 * REACH) || (cl == 1 && w < 3.0 * REACH) {
                continue;
            }
            let grip = Grip { left: cl == 0, right: cl == 2, top: row == 0, bottom: row == 2 };
            let cursor = match (row, cl) {
                (0, 0) | (2, 2) => Cursor::ResizeNwse,
                (0, 2) | (2, 0) => Cursor::ResizeNesw,
                (1, _) => Cursor::ResizeEw,
                _ => Cursor::ResizeNs,
            };
            out.push(
                el().key(format!("handle-{row}{cl}"))
                    .label("Resize")
                    .absolute(x + w * fx - REACH / 2.0, y + h * fy - REACH / 2.0)
                    .size(REACH, REACH)
                    .cursor(cursor)
                    .instant_changes()
                    .child(
                        el().absolute((REACH - HANDLE) / 2.0, (REACH - HANDLE) / 2.0)
                            .size(HANDLE, HANDLE)
                            .radius(2.0)
                            .fill(t.ink)
                            .border(1.5, t.guide)
                            .outline(0.5, 0.0, t.guide_edge)
                            .inert(),
                    )
                    .on_drag(move |s: &mut AppState, d: &mut Drag, tx: &mut Tx| on_drag(s, d, tx, p, grip, frame)),
            );
        }
    }
    out
}

const GESTURE: &str = "canvas";

fn on_drag(s: &mut AppState, d: &mut Drag, tx: &mut Tx, part: Part, grip: Grip, (w, h): (f32, f32)) {
    match d.phase {
        Phase::Down => {
            fields::commit(s);
            tx.blur();
            panel::select(s, part);
            if let Some(b) = &mut s.themes.builder {
                b.end_group();
                b.drag = Some(CanvasDrag { part, grip, start: boxes_now(b, part), moving: false });
            }
        }
        Phase::Move | Phase::Up => {
            let free = tx.mods().cmd;
            let Some(b) = &mut s.themes.builder else { return };
            // Undo or a new sample may have ended the gesture.
            let Some(mut g) = b.drag.clone() else { return };
            if d.escaped {
                if g.moving {
                    b.undo();
                }
                b.drag = None;
                b.guides.clear();
                return;
            }
            g.moving |= d.dx.hypot(d.dy) >= SLOP;
            if g.moving {
                let snap = (b.snap && !free).then_some(Snap { x: SNAP_PT / w, y: SNAP_PT / h });
                let (boxes, guides) = drag(b.draft(), &g.start, g.part, b.sample.dual(), g.grip, (d.dx / w, d.dy / h), snap);
                b.guides = guides;
                b.edit(GESTURE, |t| t.layout = LayoutKind::Free(boxes));
            }
            b.drag = Some(g);
            if d.phase == Phase::Up {
                b.drag = None;
                b.guides.clear();
                b.end_group();
            }
        }
    }
}

/// Move the selected part by frame pixels, with the arrow keys.
pub(super) fn nudge(s: &mut AppState, dx: f32, dy: f32) {
    let Some(b) = &mut s.themes.builder else { return };
    if !b.part.placeable() || b.sample == Sample::Empty {
        return;
    }
    let start = boxes_now(b, b.part);
    let (boxes, _) = drag(b.draft(), &start, b.part, b.sample.dual(), Grip::MOVE, (dx / FRAME.0, dy / FRAME.1), None);
    b.edit("nudge", |t| t.layout = LayoutKind::Free(boxes));
}

/// Free every part to be placed, exactly where it is now.
pub(super) fn place_by_hand(s: &mut AppState) {
    if let Some(b) = &s.themes.builder {
        let boxes = boxes_now(b, Part::Reference);
        edit_draft(s, "", |t| t.layout = LayoutKind::Free(boxes));
    }
}
