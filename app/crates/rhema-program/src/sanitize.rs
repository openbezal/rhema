//! Making a theme from outside (a file, an older save, a typed number) safe to lay out: every
//! number finite and inside its documented range, gradients well formed, boxes inside the frame.

use crate::theme::{Background, FracRect, Insets, LayoutKind, Rgba, TextOutline, TextShadow, TextSpec, Theme, Transition, FADE_MAX};

/// Largest inset on one side of the safe area: at least a fifth of the frame always remains.
pub const MAX_INSET: f32 = 0.4;
pub const SIZE_RANGE: (f32, f32) = (8.0, 400.0);
pub const GAP_MAX: f32 = 400.0;
pub const MAX_STOPS: usize = 8;
/// Smallest hand-placed box, as a fraction of the frame.
pub const MIN_BOX: (f32, f32) = (0.05, 0.04);

/// `v` inside `lo..=hi`, or `or` when it is not a number.
fn num(v: &mut f32, lo: f32, hi: f32, or: f32) {
    *v = if v.is_nan() { or } else { v.clamp(lo, hi) };
}

fn shadow(s: &mut Option<TextShadow>) {
    if let Some(s) = s {
        num(&mut s.dx, -100.0, 100.0, 0.0);
        num(&mut s.dy, -100.0, 100.0, 0.0);
        num(&mut s.blur, 0.0, 100.0, 0.0);
    }
}

fn outline(o: &mut Option<TextOutline>) {
    if let Some(o) = o {
        num(&mut o.width, 0.0, 40.0, 0.0);
    }
}

fn line_height(v: &mut f32) {
    // `0` means "the font's own".
    if *v != 0.0 {
        num(v, 0.8, 3.0, 1.25);
    }
}

fn family(f: &mut Option<String>) {
    if f.as_ref().is_some_and(|f| f.trim().is_empty() || f.len() > 200) {
        *f = None;
    }
}

fn text(s: &mut TextSpec, default_size: f32) {
    family(&mut s.family);
    num(&mut s.size, SIZE_RANGE.0, SIZE_RANGE.1, default_size);
    num(&mut s.weight, 100.0, 900.0, 500.0);
    num(&mut s.tracking, -20.0, 100.0, 0.0);
    line_height(&mut s.line_height);
    shadow(&mut s.shadow);
    outline(&mut s.outline);
}

/// 2–8 stops, in order, inside `0.0..=1.0`.
fn stops(stops: &mut Vec<(f32, Rgba)>) {
    stops.truncate(MAX_STOPS);
    for (p, _) in stops.iter_mut() {
        num(p, 0.0, 1.0, 0.0);
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let only = match stops.as_slice() {
        [] => Rgba::BLACK,
        [(_, c)] => *c,
        _ => return,
    };
    *stops = vec![(0.0, only), (1.0, only)];
}

fn background(b: &mut Background) {
    match b {
        Background::Transparent | Background::Solid { .. } => {}
        Background::Linear { angle_deg, stops: s } => {
            *angle_deg = if angle_deg.is_finite() { angle_deg.rem_euclid(360.0) } else { 180.0 };
            stops(s);
        }
        Background::Radial { stops: s } => stops(s),
        Background::Image { brightness, .. } | Background::Video { brightness, .. } => num(brightness, 0.0, 1.0, 1.0),
    }
}

impl Insets {
    fn sanitized(mut self) -> Insets {
        for v in [&mut self.left, &mut self.top, &mut self.right, &mut self.bottom] {
            num(v, 0.0, MAX_INSET, 0.05);
        }
        self
    }
}

impl FracRect {
    /// At least [`MIN_BOX`] big and entirely inside the frame.
    pub fn in_frame(mut self) -> FracRect {
        num(&mut self.w, MIN_BOX.0, 1.0, 0.5);
        num(&mut self.h, MIN_BOX.1, 1.0, 0.5);
        num(&mut self.x, 0.0, 1.0 - self.w, 0.0);
        num(&mut self.y, 0.0, 1.0 - self.h, 0.0);
        self
    }
}

impl Theme {
    /// Clamp every number to its documented range and repair what cannot be drawn. Applied when
    /// a theme is loaded, imported, saved and handed to the outputs.
    pub fn sanitized(mut self) -> Theme {
        background(&mut self.background);
        self.safe_area = self.safe_area.sanitized();
        match &mut self.layout {
            LayoutKind::FullScreen => {}
            LayoutKind::LowerThird { band_height } => num(band_height, 0.1, 1.0, 0.32),
            LayoutKind::Free(f) => {
                for r in [&mut f.text_box, &mut f.reference, &mut f.verse].into_iter().chain(&mut f.second) {
                    *r = r.in_frame();
                }
            }
        }
        for p in [&mut self.plate, &mut self.reference_plate].into_iter().flatten() {
            num(&mut p.radius, 0.0, 80.0, 0.0);
            num(&mut p.padding, 0.0, 120.0, 0.0);
        }
        text(&mut self.primary, 72.0);
        text(&mut self.reference, 40.0);
        let s = &mut self.secondary;
        if let Some(f) = &mut s.family {
            family(f);
        }
        let base = self.primary.size;
        for (v, lo, hi, or) in [(&mut s.size, SIZE_RANGE.0, SIZE_RANGE.1, base), (&mut s.weight, 100.0, 900.0, 500.0), (&mut s.tracking, -20.0, 100.0, 0.0)] {
            if let Some(v) = v {
                num(v, lo, hi, or);
            }
        }
        if let Some(v) = &mut s.line_height {
            line_height(v);
        }
        if let Some(v) = &mut s.shadow {
            shadow(v);
        }
        if let Some(v) = &mut s.outline {
            outline(v);
        }
        num(&mut self.reference_gap, 0.0, GAP_MAX, 28.0);
        num(&mut self.dual.primary_share, 0.1, 0.9, 0.5);
        num(&mut self.dual.gap, 0.0, GAP_MAX, 24.0);
        num(&mut self.min_font_pct, 0.2, 1.0, 0.6);
        num(&mut self.floor_px, 8.0, 200.0, 24.0);
        num(&mut self.verse_numbers.scale, 0.2, 1.5, 0.6);
        self.transition = match self.transition {
            Transition::Cut | Transition::Fade { ms: 0 } => Transition::Cut,
            Transition::Fade { ms } => Transition::Fade { ms: ms.min(FADE_MAX) },
        };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{FreeBoxes, Plate};

    #[test]
    fn clamps_ranges() {
        let mut t = Theme::lower_thirds();
        t.dual.primary_share = 2.0;
        t.plate = Some(Plate { color: Rgba::BLACK, radius: 500.0, padding: -3.0 });
        let t = t.sanitized();
        assert_eq!(t.dual.primary_share, 0.9);
        assert_eq!(t.plate.unwrap().radius, 80.0);
        assert_eq!(t.plate.unwrap().padding, 0.0);
    }

    #[test]
    fn a_fade_is_never_longer_than_a_second() {
        let fix = |ms| Theme { transition: Transition::Fade { ms }, ..Theme::classic_dark() }.sanitized().transition;
        assert_eq!(fix(90_000), Transition::Fade { ms: 1000 });
        assert_eq!(fix(250), Transition::Fade { ms: 250 });
        assert_eq!(fix(0), Transition::Cut);
    }

    /// A built-in is already clean, so saving one unchanged never changes how it looks.
    #[test]
    fn leaves_good_themes_alone() {
        for t in Theme::builtins() {
            assert_eq!(t.clone().sanitized(), t);
        }
    }

    #[test]
    fn nothing_survives_as_nan_or_infinite() {
        let bad = f32::NAN;
        let mut t = Theme::classic_dark();
        t.primary.size = bad;
        t.primary.weight = f32::INFINITY;
        t.primary.line_height = bad;
        t.primary.tracking = bad;
        t.primary.shadow = Some(TextShadow { dx: bad, dy: f32::NEG_INFINITY, blur: bad, color: Rgba::BLACK });
        t.primary.outline = Some(TextOutline { width: bad, color: Rgba::BLACK });
        t.reference.size = f32::NEG_INFINITY;
        t.secondary.size = Some(bad);
        t.secondary.weight = Some(bad);
        t.safe_area = Insets { left: bad, top: 3.0, right: -1.0, bottom: f32::INFINITY };
        t.background = Background::Linear { angle_deg: bad, stops: vec![(bad, Rgba::WHITE)] };
        t.layout = LayoutKind::Free(FreeBoxes {
            text_box: FracRect::new(bad, bad, bad, bad),
            reference: FracRect::new(0.9, 0.9, 0.5, 0.5),
            verse: FracRect::new(-4.0, 0.0, 0.0, 9.0),
            second: Some(FracRect::new(0.0, bad, 0.3, 0.3)),
        });
        t.reference_gap = bad;
        t.dual.gap = bad;
        t.min_font_pct = bad;
        t.floor_px = bad;
        t.verse_numbers.scale = bad;
        let t = t.sanitized();
        // JSON has no NaN or infinity: they would be written as null.
        let json = serde_json::to_value(&t).unwrap();
        for key in ["primary", "reference", "safe_area", "background", "layout", "dual"] {
            let nulls = json[key].to_string().matches("null").count();
            let allowed = match key {
                "primary" => 1, // no font named; shadow and outline are set
                "reference" => 3,
                _ => 0,
            };
            assert_eq!(nulls, allowed, "{key}: {}", json[key]);
        }
        assert!(t.secondary.size.unwrap().is_finite());
        assert!(t.reference_gap.is_finite() && t.min_font_pct.is_finite() && t.floor_px.is_finite());
        assert!(t.safe_area.left + t.safe_area.right <= 0.8 && t.safe_area.top + t.safe_area.bottom <= 0.8);
        let LayoutKind::Free(f) = t.layout else { panic!("still hand-placed") };
        for r in [f.text_box, f.reference, f.verse, f.second.unwrap()] {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= 1.0 + 1e-6 && r.y + r.h <= 1.0 + 1e-6, "{r:?}");
        }
    }

    #[test]
    fn gradients_always_have_two_ordered_stops() {
        let fix = |s: Vec<(f32, Rgba)>| {
            let mut t = Theme::classic_dark();
            t.background = Background::Radial { stops: s };
            match t.sanitized().background {
                Background::Radial { stops } => stops,
                _ => unreachable!(),
            }
        };
        assert_eq!(fix(vec![]).len(), 2);
        assert_eq!(fix(vec![(0.4, Rgba::WHITE)]), vec![(0.0, Rgba::WHITE), (1.0, Rgba::WHITE)]);
        assert_eq!(fix(vec![(1.7, Rgba::WHITE), (0.2, Rgba::BLACK)]), vec![(0.2, Rgba::BLACK), (1.0, Rgba::WHITE)]);
        assert_eq!(fix(vec![(0.5, Rgba::WHITE); 20]).len(), MAX_STOPS);
    }
}
