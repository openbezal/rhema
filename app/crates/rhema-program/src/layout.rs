//! Deterministic scene geometry: every rect and font size is computed here, in pixels, from the
//! theme, frame size and a [`Measurer`]. The view only turns this into Rune elements, so layout
//! is testable headlessly and drawing uses exactly the sizes measurement chose.

use crate::fit::{self, PageText};
use crate::measure::{Measurer, Resolved};
use crate::scene::ProgramScene;
use crate::theme::{DualArrangement, FracRect, LayoutKind, Plate, RefPosition, TextAlign, TextSpec, Theme, VAlign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w: w.max(0.0), h: h.max(0.0) }
    }
    pub fn deflate(self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    /// `f` of a `w × h` frame, in pixels.
    pub fn of_frame(f: FracRect, w: f32, h: f32) -> Rect {
        Rect::new(f.x * w, f.y * h, f.w * w, f.h * h)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, o: &Rect) -> bool {
        o.x >= self.x - 0.5 && o.y >= self.y - 0.5 && o.right() <= self.right() + 0.5 && o.bottom() <= self.bottom() + 0.5
    }
}

/// Frame-level geometry for a theme at a size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub width: f32,
    pub height: f32,
    /// `height / 1080`.
    pub scale: f32,
    pub safe: Rect,
    /// The text block (plate rect when the theme has a plate).
    pub block: Rect,
    /// The block deflated by plate padding: text never leaves this box (OUT-73).
    pub inner: Rect,
}

impl Geometry {
    pub fn new(theme: &Theme, width: u32, height: u32) -> Geometry {
        let (w, h) = (width as f32, height as f32);
        let scale = h / 1080.0;
        let s = theme.safe_area;
        let safe = Rect::new(w * s.left, h * s.top, w * (1.0 - s.left - s.right), h * (1.0 - s.top - s.bottom));
        let block = match theme.layout {
            LayoutKind::FullScreen => safe,
            LayoutKind::LowerThird { band_height } => {
                let bh = safe.h * band_height.clamp(0.1, 1.0);
                Rect::new(safe.x, safe.bottom() - bh, safe.w, bh)
            }
            LayoutKind::Free(f) => Rect::of_frame(f.text_box, w, h),
        };
        let pad = theme.plate.map_or(0.0, |p| p.padding * scale);
        Geometry { width: w, height: h, scale, safe, block, inner: block.deflate(pad) }
    }
}

/// Space between the reference's own box and its text, left/right and top/bottom.
fn tag_padding(p: &Plate, scale: f32) -> (f32, f32) {
    (p.padding * scale, p.padding * 0.5 * scale)
}

/// The box that hugs a reference of `(w, h)` inside `area`, on the side its text lines up with.
fn tag_box(theme: &Theme, p: &Plate, scale: f32, area: Rect, (w, h): (f32, f32)) -> Rect {
    let (px, py) = tag_padding(p, scale);
    let (tw, th) = ((w + 2.0 * px).min(area.w), (h + 2.0 * py).min(area.h));
    let x = match theme.reference.align {
        TextAlign::Left | TextAlign::Justify => 0.0,
        TextAlign::Center => (area.w - tw) / 2.0,
        TextAlign::Right => area.w - tw,
    };
    let y = match theme.reference.valign {
        VAlign::Top => 0.0,
        VAlign::Center => (area.h - th) / 2.0,
        VAlign::Bottom => area.h - th,
    };
    Rect::new(area.x + x, area.y + y, tw, th)
}

/// Body regions inside `geo.inner` once the reference takes its measured size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Regions {
    /// The text box: `geo.block`, less what a reference in a box of its own takes.
    pub block: Rect,
    /// The reference's own box, when the theme gives it one.
    pub tag: Option<Rect>,
    pub reference: Rect,
    pub primary: Rect,
    pub secondary: Option<Rect>,
}

pub fn regions(theme: &Theme, geo: &Geometry, (ref_w, ref_h): (f32, f32), dual: bool) -> Regions {
    let tagged = theme.reference_plate.as_ref().filter(|_| ref_h > 0.0);
    let text_in = |p: &Plate, tag: Rect| {
        let (px, py) = tag_padding(p, geo.scale);
        Rect::new(tag.x + px, tag.y + py, tag.w - 2.0 * px, tag.h - 2.0 * py)
    };
    if let LayoutKind::Free(f) = theme.layout {
        let px = |r| Rect::of_frame(r, geo.width, geo.height);
        let area = px(f.reference);
        let tag = tagged.map(|p| tag_box(theme, p, geo.scale, area, (ref_w, ref_h)));
        let reference = tagged.zip(tag).map_or(area, |(p, t)| text_in(p, t));
        let at = |primary, secondary| Regions { block: geo.block, tag, reference, primary, secondary };
        return match f.second {
            Some(s) if dual => at(px(f.verse), Some(px(s))),
            Some(s) => at(px(f.verse.union(s)), None),
            None => {
                let (p, s) = split_body(theme, geo, px(f.verse), dual);
                at(p, s)
            }
        };
    }
    if let Some(p) = tagged {
        let b = geo.block;
        let th = (ref_h + 2.0 * tag_padding(p, geo.scale).1).min(b.h);
        let gap = theme.reference_gap * geo.scale;
        let rest = (b.h - th - gap).max(0.0);
        let (row, block) = match theme.reference_position {
            RefPosition::Above => (Rect::new(b.x, b.y, b.w, th), Rect::new(b.x, b.bottom() - rest, b.w, rest)),
            RefPosition::Below => (Rect::new(b.x, b.bottom() - th, b.w, th), Rect::new(b.x, b.y, b.w, rest)),
        };
        let tag = tag_box(theme, p, geo.scale, row, (ref_w, ref_h));
        let body = block.deflate(theme.plate.map_or(0.0, |p| p.padding * geo.scale));
        let (primary, secondary) = split_body(theme, geo, body, dual);
        return Regions { block, tag: Some(tag), reference: text_in(p, tag), primary, secondary };
    }
    let inner = geo.inner;
    let gap = if ref_h > 0.0 { theme.reference_gap * geo.scale } else { 0.0 };
    let body_h = (inner.h - ref_h - gap).max(0.0);
    let (reference, body) = match theme.reference_position {
        RefPosition::Above => (Rect::new(inner.x, inner.y, inner.w, ref_h), Rect::new(inner.x, inner.y + ref_h + gap, inner.w, body_h)),
        RefPosition::Below => (Rect::new(inner.x, inner.bottom() - ref_h, inner.w, ref_h), Rect::new(inner.x, inner.y, inner.w, body_h)),
    };
    let (primary, secondary) = split_body(theme, geo, body, dual);
    Regions { block: geo.block, tag: None, reference, primary, secondary }
}

/// Share `body` between the two languages, or give it all to one.
fn split_body(theme: &Theme, geo: &Geometry, body: Rect, dual: bool) -> (Rect, Option<Rect>) {
    if !dual {
        return (body, None);
    }
    let share = theme.dual.primary_share.clamp(0.1, 0.9);
    let dgap = theme.dual.gap * geo.scale;
    let (p, s) = match theme.dual.arrangement {
        DualArrangement::Stacked => {
            let ph = (body.h - dgap).max(0.0) * share;
            (Rect::new(body.x, body.y, body.w, ph), Rect::new(body.x, body.y + ph + dgap, body.w, body.h - ph - dgap))
        }
        DualArrangement::SideBySide => {
            let pw = (body.w - dgap).max(0.0) * share;
            (Rect::new(body.x, body.y, pw, body.h), Rect::new(body.x + pw + dgap, body.y, body.w - pw - dgap, body.h))
        }
    };
    (p, Some(s))
}

/// Minimum body size before paging: `min_font_pct` of the theme size, never below the floor.
pub fn min_size(theme: &Theme, geo: &Geometry, full: f32) -> f32 {
    (full * theme.min_font_pct).max(theme.floor_px * geo.scale).min(full)
}

/// The reference wraps to at most two lines, then shrinks to 70 % (OUT-05). A hand-placed box is
/// a fixed height, so there it shrinks as far as the floor to stay inside. Returns its style and
/// measured size.
pub fn fit_reference(m: &dyn Measurer, reference: &str, theme: &Theme, geo: &Geometry) -> (Resolved, (f32, f32)) {
    let base = Resolved::from_spec(&theme.reference, geo.scale, 1.0);
    if reference.is_empty() {
        return (base, (0.0, 0.0));
    }
    let full = base.size;
    let (px, py) = theme.reference_plate.map_or((0.0, 0.0), |p| tag_padding(&p, geo.scale));
    let (w, max_h, min) = match theme.layout {
        LayoutKind::Free(f) => (f.reference.w * geo.width - 2.0 * px, Some(f.reference.h * geo.height - 2.0 * py), (theme.floor_px * geo.scale).min(full * 0.7)),
        // Never taller than a third of the block.
        _ if theme.reference_plate.is_some() => (geo.block.w - 2.0 * px, None, full * 0.7),
        _ => (geo.inner.w, None, full * 0.7),
    };
    // Line heights are whole pixels, so a box sized at one output may be a hair short at another.
    let too_tall = |size: f32| max_h.is_some_and(|h| m.measure(reference, &[], &base.at(size), w).1 > h * 1.02 + 1.0);
    let mut size = full;
    while size > min && (m.lines(reference, &base.at(size), w) > 2 || too_tall(size)) {
        size = (size - 0.5).max(min);
    }
    let style = base.at(size);
    let (tw, h) = m.measure(reference, &[], &style, w);
    // A box drawn at exactly the measured width could wrap its last word on a rounding error.
    (style, ((tw.ceil() + 2.0).min(w.max(0.0)), h.min(max_h.unwrap_or(geo.inner.h / 3.0).max(0.0))))
}

/// One positioned text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextBox {
    /// Region the text is fitted into (clip box).
    pub rect: Rect,
    pub text: PageText,
    pub style: Resolved,
    pub spec: TextSpec,
    /// Measured text height at `style.size` (≤ `rect.h` when `fits`).
    pub text_h: f32,
    pub fits: bool,
}

impl TextBox {
    /// Top of the text inside its region, per vertical alignment.
    pub fn text_y(&self) -> f32 {
        let spare = (self.rect.h - self.text_h).max(0.0);
        self.rect.y
            + match self.spec.valign {
                VAlign::Top => 0.0,
                VAlign::Center => spare / 2.0,
                VAlign::Bottom => spare,
            }
    }
}

/// Full scene geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneLayout {
    pub geometry: Geometry,
    pub plate: Option<(Rect, Plate)>,
    /// The reference's own box (OUT-73a).
    pub reference_plate: Option<(Rect, Plate)>,
    pub reference: Option<TextBox>,
    pub primary: Option<TextBox>,
    pub secondary: Option<TextBox>,
}

fn fit_box(m: &dyn Measurer, rect: Rect, text: &PageText, spec: &TextSpec, theme: &Theme, geo: &Geometry) -> TextBox {
    let base = Resolved::from_spec(spec, geo.scale, theme.verse_numbers.scale);
    // Below the minimum only down to the floor (Shrink policy, or a page the main output's
    // geometry split but this output's smaller box cannot hold).
    let floor = (theme.floor_px * geo.scale).min(base.size);
    let f = fit::fit_size(m, text, &base, rect.w, rect.h, floor, base.size);
    let style = base.at(f.size);
    let text_h = m.measure(&text.text, &text.marks, &style, rect.w).1;
    TextBox { rect, text: text.clone(), style, spec: spec.clone(), text_h, fits: f.fits }
}

/// Lay out a scene. Text-free scenes (Clear / Black) have no boxes and no plate.
pub fn layout(scene: &ProgramScene, m: &dyn Measurer) -> SceneLayout {
    let theme = &*scene.theme;
    let mut geo = Geometry::new(theme, scene.width, scene.height);
    let Some(text) = &scene.text else {
        return SceneLayout { geometry: geo, plate: None, reference_plate: None, reference: None, primary: None, secondary: None };
    };
    let (ref_style, ref_size) = fit_reference(m, &text.reference, theme, &geo);
    let regions = regions(theme, &geo, ref_size, text.secondary.is_some());
    geo.block = regions.block;
    geo.inner = regions.block.deflate(theme.plate.map_or(0.0, |p| p.padding * geo.scale));
    let reference = (!text.reference.is_empty()).then(|| TextBox {
        rect: regions.reference,
        text: PageText::plain(text.reference.clone()),
        style: ref_style,
        spec: theme.reference.clone(),
        text_h: ref_size.1,
        fits: true,
    });
    // Stacked dual language with centred text: pull the two languages together around the gap
    // instead of centring each in its half.
    let stacked = theme.dual.arrangement == DualArrangement::Stacked && regions.secondary.is_some_and(|s| s.y >= regions.primary.bottom() - 1.0);
    let mut pspec = theme.primary.clone();
    let mut sspec = theme.secondary_spec();
    if stacked && pspec.valign == VAlign::Center {
        pspec.valign = VAlign::Bottom;
    }
    if stacked && sspec.valign == VAlign::Center {
        sspec.valign = VAlign::Top;
    }
    let primary = Some(fit_box(m, regions.primary, &text.primary, &pspec, theme, &geo));
    let secondary = match (&text.secondary, regions.secondary) {
        (Some(s), Some(r)) => Some(fit_box(m, r, s, &sspec, theme, &geo)),
        _ => None,
    };
    SceneLayout { geometry: geo, plate: theme.plate.map(|p| (geo.block, p)), reference_plate: regions.tag.zip(theme.reference_plate), reference, primary, secondary }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::measure::MonoMeasurer;
    use crate::scene::{Backdrop, SceneText};
    use crate::theme::FreeBoxes;

    fn scene(theme: Theme, w: u32, h: u32, body: &str, secondary: Option<&str>) -> ProgramScene {
        ProgramScene {
            width: w,
            height: h,
            theme: Arc::new(theme),
            backdrop: Backdrop::Theme,
            text: Some(SceneText {
                reference: "John 3:16 · KJV".into(),
                primary: PageText::plain(body),
                secondary: secondary.map(PageText::plain),
                page: 0,
                pages: 1,
            }),
            image: None,
            stamp: None,
        }
    }

    #[test]
    fn boxes_stay_inside_the_safe_area_at_every_size() {
        for (w, h) in [(1280, 720), (1920, 1080), (3840, 2160)] {
            for theme in Theme::builtins() {
                let l = layout(&scene(theme.clone(), w, h, "For God so loved the world, that he gave his only begotten Son.", Some("Nítorí Ọlọ́run fẹ́ aráyé.")), &MonoMeasurer);
                let safe = l.geometry.safe;
                for b in [&l.reference, &l.primary, &l.secondary].into_iter().flatten() {
                    assert!(safe.contains(&b.rect), "{} {w}x{h}: {:?} outside {:?}", theme.id, b.rect, safe);
                    assert!(b.fits);
                    assert!(b.text_h <= b.rect.h + 0.5);
                }
            }
        }
    }

    #[test]
    fn text_scales_with_frame_height() {
        let a = layout(&scene(Theme::classic_dark(), 1920, 1080, "Jesus wept.", None), &MonoMeasurer);
        let b = layout(&scene(Theme::classic_dark(), 1280, 720, "Jesus wept.", None), &MonoMeasurer);
        let (sa, sb) = (a.primary.unwrap().style.size, b.primary.unwrap().style.size);
        assert!((sb - sa * 720.0 / 1080.0).abs() < 1.0, "{sa} vs {sb}");
    }

    #[test]
    fn dual_regions_respect_share_and_gap() {
        let mut t = Theme::classic_dark();
        t.dual.primary_share = 0.6;
        let l = layout(&scene(t, 1920, 1080, "aaa", Some("bbb")), &MonoMeasurer);
        let (p, s) = (l.primary.unwrap().rect, l.secondary.unwrap().rect);
        assert!(p.bottom() < s.y, "stacked with a gap");
        let ratio = p.h / (p.h + s.h);
        assert!((ratio - 0.6).abs() < 0.01, "{ratio}");
        let lt = layout(&scene(Theme::lower_thirds(), 1920, 1080, "aaa", Some("bbb")), &MonoMeasurer);
        let (p, s) = (lt.primary.unwrap().rect, lt.secondary.unwrap().rect);
        assert!(p.right() < s.x, "lower third puts languages side by side");
    }

    #[test]
    fn long_reference_wraps_then_shrinks_to_70_percent() {
        let mut t = Theme::classic_dark();
        t.reference.size = 200.0;
        let geo = Geometry::new(&t, 1920, 1080);
        let long = "Song of Solomon 2:10–13 · NKJV · YOR and a deliberately long reference string";
        let (style, h) = fit_reference(&MonoMeasurer, long, &t, &geo);
        assert!(style.size >= 140.0 - 0.01 && style.size < 200.0, "{}", style.size);
        assert!(h.1 <= geo.inner.h / 3.0 + 0.01);
    }

    /// Hand-placed boxes seeded from the automatic layout draw exactly the same picture.
    #[test]
    fn free_boxes_seeded_from_a_layout_move_nothing() {
        for theme in Theme::builtins() {
            for second in [None, Some("Nítorí Ọlọ́run fẹ́ aráyé.")] {
                let before = layout(&scene(theme.clone(), 1920, 1080, "For God so loved the world.", second), &MonoMeasurer);
                let frac = |r: Rect| FracRect::new(r.x / 1920.0, r.y / 1080.0, r.w / 1920.0, r.h / 1080.0);
                let mut free = theme.clone();
                free.layout = LayoutKind::Free(FreeBoxes {
                    text_box: frac(before.geometry.block),
                    reference: frac(before.reference_plate.map_or(before.reference.as_ref().unwrap().rect, |t| t.0)),
                    verse: frac(before.primary.as_ref().unwrap().rect),
                    second: before.secondary.as_ref().map(|b| frac(b.rect)),
                });
                let after = layout(&scene(free, 1920, 1080, "For God so loved the world.", second), &MonoMeasurer);
                for (a, b) in [(before.plate, after.plate), (before.reference_plate, after.reference_plate)] {
                    assert_eq!(a.is_some(), b.is_some());
                    if let (Some((a, _)), Some((b, _))) = (a, b) {
                        assert!((a.x - b.x).abs() < 0.1 && (a.y - b.y).abs() < 0.1 && (a.w - b.w).abs() < 0.1 && (a.h - b.h).abs() < 0.1, "{}: {a:?} {b:?}", theme.id);
                    }
                }
                for (a, b) in [(&before.reference, &after.reference), (&before.primary, &after.primary), (&before.secondary, &after.secondary)] {
                    let (Some(a), Some(b)) = (a, b) else {
                        assert_eq!(a.is_some(), b.is_some());
                        continue;
                    };
                    assert_eq!(a.style.size, b.style.size, "{}", theme.id);
                    assert!((a.text_y() - b.text_y()).abs() < 0.1 && (a.rect.x - b.rect.x).abs() < 0.1, "{}", theme.id);
                }
            }
        }
    }

    #[test]
    fn one_language_uses_both_hand_placed_boxes() {
        let mut t = Theme::classic_dark();
        t.layout = LayoutKind::Free(FreeBoxes {
            text_box: FracRect::new(0.1, 0.1, 0.8, 0.8),
            reference: FracRect::new(0.1, 0.1, 0.8, 0.1),
            verse: FracRect::new(0.1, 0.2, 0.8, 0.3),
            second: Some(FracRect::new(0.1, 0.6, 0.8, 0.3)),
        });
        let l = layout(&scene(t.clone(), 1000, 1000, "aaa", None), &MonoMeasurer);
        let both = Rect::new(100.0, 200.0, 800.0, 700.0);
        let r = l.primary.unwrap().rect;
        assert!(both.contains(&r) && r.contains(&both), "{r:?}");
        let l = layout(&scene(t, 1000, 1000, "aaa", Some("bbb")), &MonoMeasurer);
        assert!((l.secondary.unwrap().rect.y - 600.0).abs() < 0.01);
    }

    #[test]
    fn plate_padding_deflates_the_text_box() {
        let t = Theme::lower_thirds();
        let l = layout(&scene(t.clone(), 1920, 1080, "aaa", None), &MonoMeasurer);
        let (plate, p) = l.plate.unwrap();
        let pad = p.padding;
        assert!(l.primary.as_ref().unwrap().rect.x >= plate.x + pad - 0.01);
        assert!(l.primary.unwrap().rect.bottom() <= plate.bottom() - pad + 0.01);
    }
}
