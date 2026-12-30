//! Placing elements by hand on the canvas: boxes, dragging, resizing and snapping. All in
//! fractions of the frame, with no UI state, so it is testable by itself.

use std::sync::Arc;

use rhema_program::theme::LayoutKind;
use rhema_program::{FracRect, FreeBoxes, ProgramScene, Rect, RuneMeasurer, Theme, layout, sanitize::MIN_BOX};

use super::sample::Sample;

/// Something in the parts list. Layout and Background fill the frame; the rest can be placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Part {
    #[default]
    Layout,
    Background,
    TextBox,
    Reference,
    Verse,
    Second,
}

impl Part {
    pub const ALL: [Part; 6] = [Part::Layout, Part::Background, Part::TextBox, Part::Reference, Part::Verse, Part::Second];

    pub fn label(self) -> &'static str {
        match self {
            Part::Layout => "Layout",
            Part::Background => "Background",
            Part::TextBox => "Text box",
            Part::Reference => "Reference",
            Part::Verse => "Verse",
            Part::Second => "Second language",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Part::Layout => "layout",
            Part::Background => "background",
            Part::TextBox => "text-box",
            Part::Reference => "reference",
            Part::Verse => "verse",
            Part::Second => "second",
        }
    }
    pub fn placeable(self) -> bool {
        !matches!(self, Part::Layout | Part::Background)
    }
}

/// What a drag changes: the whole box, or the edges it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Grip {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
}

impl Grip {
    pub const MOVE: Grip = Grip { left: false, top: false, right: false, bottom: false };
    pub fn is_move(self) -> bool {
        self == Grip::MOVE
    }
}

/// An alignment line shown while a drag is snapped to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub vertical: bool,
    pub at: f32,
}

/// How near an edge must come before it snaps, per axis, in fractions of the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snap {
    pub x: f32,
    pub y: f32,
}

/// Where everything sits now, whatever the layout kind, so a drag can start without anything
/// jumping (OUT-72). `scene` supplies the text: the reference's height depends on it.
pub fn boxes(theme: &Theme, scene: &ProgramScene) -> FreeBoxes {
    if let LayoutKind::Free(f) = theme.layout {
        return f;
    }
    let mut scene = scene.clone();
    scene.theme = Arc::new(theme.clone());
    if scene.text.is_none() {
        scene.text = Sample::Short.scene(&scene.theme, 0, None).0.text;
    }
    let l = layout(&scene, &RuneMeasurer);
    let (w, h) = (l.geometry.width, l.geometry.height);
    let frac = |r: Rect| FracRect::new(r.x / w, r.y / h, r.w / w, r.h / h);
    let text_box = frac(l.geometry.block);
    let of = |b: &Option<rhema_program::layout::TextBox>| b.as_ref().map(|b| frac(b.rect));
    let verse = of(&l.primary).unwrap_or(text_box);
    FreeBoxes {
        text_box,
        reference: of(&l.reference).unwrap_or(text_box),
        verse: of(&l.secondary).map_or(verse, |s| verse.union(s)),
        second: None,
    }
}

/// `boxes` with the second language in a box of its own, exactly where it is drawn now.
pub fn split_second(theme: &Theme, mut b: FreeBoxes, scene: &ProgramScene) -> FreeBoxes {
    if b.second.is_some() {
        return b;
    }
    let mut t = theme.clone();
    t.layout = LayoutKind::Free(b);
    let mut scene = scene.clone();
    scene.theme = Arc::new(t);
    let l = layout(&scene, &RuneMeasurer);
    let (w, h) = (l.geometry.width, l.geometry.height);
    let frac = |r: Rect| FracRect::new(r.x / w, r.y / h, r.w / w, r.h / h);
    if let (Some(p), Some(s)) = (&l.primary, &l.secondary) {
        b.verse = frac(p.rect);
        b.second = Some(frac(s.rect));
    }
    b
}

/// The box of `part`. With one language on screen the verse covers both language boxes.
pub fn rect_of(b: &FreeBoxes, part: Part, dual: bool) -> FracRect {
    match part {
        Part::Reference => b.reference,
        Part::Verse => match b.second {
            Some(s) if !dual => b.verse.union(s),
            _ => b.verse,
        },
        Part::Second => b.second.unwrap_or(b.verse),
        _ => b.text_box,
    }
}

/// Put `part` at `to`, taking along what sits inside it.
pub fn set_rect(b: &FreeBoxes, part: Part, dual: bool, to: FracRect) -> FreeBoxes {
    let from = rect_of(b, part, dual);
    let carry = |r: FracRect| {
        let (kx, ky) = (to.w / from.w.max(1e-6), to.h / from.h.max(1e-6));
        FracRect::new(to.x + (r.x - from.x) * kx, to.y + (r.y - from.y) * ky, r.w * kx, r.h * ky).in_frame()
    };
    let mut out = *b;
    match part {
        Part::Reference => out.reference = to,
        Part::Second => out.second = Some(to),
        Part::Verse => match b.second {
            Some(s) if !dual => {
                out.verse = carry(b.verse);
                out.second = Some(carry(s));
            }
            _ => out.verse = to,
        },
        _ => {
            out.text_box = to;
            out.reference = carry(b.reference);
            out.verse = carry(b.verse);
            out.second = b.second.map(carry);
        }
    }
    out
}

/// The lines `part` can snap to: the frame, its middle, the safe area and the other elements.
fn targets(theme: &Theme, b: &FreeBoxes, part: Part, dual: bool) -> (Vec<f32>, Vec<f32>) {
    let s = theme.safe_area;
    let (mut xs, mut ys) = (vec![0.0, s.left, 0.5, 1.0 - s.right, 1.0], vec![0.0, s.top, 0.5, 1.0 - s.bottom, 1.0]);
    if part != Part::TextBox {
        let mut others = vec![Part::Reference, Part::Verse];
        if theme.plate.is_some() {
            others.push(Part::TextBox);
        }
        if dual {
            others.push(Part::Second);
        }
        for o in others.into_iter().filter(|o| *o != part) {
            let r = rect_of(b, o, dual);
            xs.extend([r.x, r.x + r.w / 2.0, r.x + r.w]);
            ys.extend([r.y, r.y + r.h / 2.0, r.y + r.h]);
        }
    }
    (xs, ys)
}

/// The smallest shift that lands one of `points` on one of `targets` within `tol`.
fn nearest(points: &[f32], targets: &[f32], tol: f32) -> Option<(f32, f32)> {
    points
        .iter()
        .flat_map(|p| targets.iter().map(move |t| (t - p, *t)))
        .filter(|(d, _)| d.abs() <= tol)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// Drag `part` from where `start` had it by `(dx, dy)`: always inside the frame and never
/// smaller than a readable box.
pub fn drag(theme: &Theme, start: &FreeBoxes, part: Part, dual: bool, grip: Grip, (dx, dy): (f32, f32), snap: Option<Snap>) -> (FreeBoxes, Vec<Guide>) {
    let from = rect_of(start, part, dual);
    let tol = snap.unwrap_or_default();
    let (xs, ys) = if snap.is_some() { targets(theme, start, part, dual) } else { Default::default() };
    // One axis: `lo`/`hi` say which edges move; neither means the box moves whole.
    let axis = |p: f32, len: f32, d: f32, lo: bool, hi: bool, min: f32, lines: &[f32], tol: f32| -> (f32, f32, Option<f32>) {
        let (mut a, mut z) = (p, p + len);
        if !lo && !hi {
            a = (p + d).clamp(0.0, (1.0 - len).max(0.0));
            if let Some((shift, at)) = nearest(&[a, a + len / 2.0, a + len], lines, tol)
                && a + shift >= -1e-4
                && a + shift + len <= 1.0 + 1e-4
            {
                return ((a + shift).max(0.0), len, Some(at));
            }
            return (a, len, None);
        }
        let edge = if lo { &mut a } else { &mut z };
        *edge += d;
        let hit = nearest(&[*edge], lines, tol);
        if let Some((shift, _)) = hit {
            *edge += shift;
        }
        let wanted = *edge;
        if lo {
            a = a.clamp(0.0, (z - min).max(0.0));
        } else {
            z = z.clamp((a + min).min(1.0), 1.0);
        }
        let kept = if lo { a } else { z };
        (a, z - a, hit.map(|h| h.1).filter(|_| (kept - wanted).abs() < 1e-4))
    };
    let resizing = !grip.is_move();
    let (x, w, gx) = if resizing && !grip.left && !grip.right {
        (from.x, from.w, None)
    } else {
        axis(from.x, from.w, dx, grip.left, grip.right, MIN_BOX.0, &xs, tol.x)
    };
    let (y, h, gy) = if resizing && !grip.top && !grip.bottom {
        (from.y, from.h, None)
    } else {
        axis(from.y, from.h, dy, grip.top, grip.bottom, MIN_BOX.1, &ys, tol.y)
    };
    let mut guides = Vec::new();
    guides.extend(gx.map(|at| Guide { vertical: true, at }));
    guides.extend(gy.map(|at| Guide { vertical: false, at }));
    (set_rect(start, part, dual, FracRect::new(x, y, w, h)), guides)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: FreeBoxes = FreeBoxes {
        text_box: FracRect::new(0.1, 0.1, 0.8, 0.8),
        reference: FracRect::new(0.2, 0.15, 0.6, 0.1),
        verse: FracRect::new(0.2, 0.3, 0.6, 0.5),
        second: None,
    };

    fn inside(r: FracRect) -> bool {
        r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= 1.0 + 1e-4 && r.y + r.h <= 1.0 + 1e-4 && r.w >= MIN_BOX.0 - 1e-4 && r.h >= MIN_BOX.1 - 1e-4
    }

    #[test]
    fn drags_and_resizes_never_leave_the_frame() {
        let t = Theme::classic_dark();
        let grips = [
            Grip::MOVE,
            Grip { left: true, top: true, ..Grip::MOVE },
            Grip { right: true, ..Grip::MOVE },
            Grip { bottom: true, right: true, ..Grip::MOVE },
            Grip { top: true, ..Grip::MOVE },
        ];
        for part in [Part::TextBox, Part::Reference, Part::Verse] {
            for grip in grips {
                for d in [(-3.0, -3.0), (3.0, 3.0), (0.4, -0.2), (-0.05, 0.9)] {
                    for snap in [None, Some(Snap { x: 0.01, y: 0.01 })] {
                        let (b, _) = drag(&t, &START, part, false, grip, d, snap);
                        for r in [b.text_box, b.reference, b.verse] {
                            assert!(inside(r), "{part:?} {grip:?} {d:?}: {r:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moving_snaps_to_the_middle_and_shows_the_line() {
        let t = Theme::classic_dark();
        let start = set_rect(&START, Part::Reference, false, FracRect::new(0.1, 0.15, 0.5, 0.1));
        // Its middle would land at 0.496.
        let (b, guides) = drag(&t, &start, Part::Reference, false, Grip::MOVE, (0.146, 0.0), Some(Snap { x: 0.01, y: 0.0 }));
        assert!((b.reference.x + b.reference.w / 2.0 - 0.5).abs() < 1e-5);
        assert!(guides.contains(&Guide { vertical: true, at: 0.5 }));
        let (free, guides) = drag(&t, &start, Part::Reference, false, Grip::MOVE, (0.146, 0.0), None);
        assert!((free.reference.x - 0.246).abs() < 1e-5 && guides.is_empty());
    }

    #[test]
    fn the_text_box_carries_what_is_inside_it() {
        let t = Theme::lower_thirds();
        let (b, _) = drag(&t, &START, Part::TextBox, false, Grip::MOVE, (0.05, 0.05), None);
        assert!((b.verse.x - 0.25).abs() < 1e-5 && (b.reference.y - 0.2).abs() < 1e-5);
        let (b, _) = drag(&t, &START, Part::TextBox, false, Grip { right: true, ..Grip::MOVE }, (-0.4, 0.0), None);
        assert!((b.text_box.w - 0.4).abs() < 1e-5 && (b.verse.w - 0.3).abs() < 1e-5);
    }

    #[test]
    fn one_language_moves_both_boxes_together() {
        let t = Theme::classic_dark();
        let start = FreeBoxes { verse: FracRect::new(0.2, 0.3, 0.6, 0.2), second: Some(FracRect::new(0.2, 0.55, 0.6, 0.2)), ..START };
        let (b, _) = drag(&t, &start, Part::Verse, false, Grip::MOVE, (0.0, 0.1), None);
        assert!((b.verse.y - 0.4).abs() < 1e-5 && (b.second.unwrap().y - 0.65).abs() < 1e-5);
        let (b, _) = drag(&t, &start, Part::Verse, true, Grip::MOVE, (0.0, 0.1), None);
        assert_eq!(b.second, start.second, "with two on screen each moves alone");
    }
}
