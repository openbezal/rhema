//! `SceneLayout` → Rune `El`. Every element is absolutely positioned from the layout, so the
//! picture is exactly what [`crate::layout`] measured.

use rune::{Align, El, SurfaceFit, el, rich, row};

use crate::layout::{self, SceneLayout, TextBox};
use crate::measure::{Measurer, RuneMeasurer};
use crate::scene::{Backdrop, ProgramScene};
use crate::theme::{Background, ImageFit, Rgba, TextAlign};

/// Probe stamp: 16 blocks, `STAMP_BLOCK` px at 1080 lines, along the top-left edge.
pub const STAMP_BITS: usize = 16;
pub const STAMP_BLOCK: f32 = 40.0;

/// The full program picture for `scene`, measured with Rune's text system on this thread.
pub fn scene_el(scene: &ProgramScene) -> El {
    scene_el_with(scene, &RuneMeasurer)
}

pub fn scene_el_with(scene: &ProgramScene, m: &dyn Measurer) -> El {
    let l = layout::layout(scene, m);
    build(scene, &l)
}

fn background(mut root: El, scene: &ProgramScene, w: f32, h: f32) -> El {
    match &scene.theme.background {
        Background::Transparent => root,
        Background::Solid { color } => root.fill(color.to_color()),
        Background::Linear { angle_deg, stops } => {
            let stops: Vec<(f32, rune::Color)> = stops.iter().take(8).map(|(p, c)| (*p, c.to_color())).collect();
            root.linear_gradient(angle_deg.to_radians(), stops)
        }
        Background::Radial { stops } => {
            let stops: Vec<(f32, rune::Color)> = stops.iter().take(8).map(|(p, c)| (*p, c.to_color())).collect();
            let r = (w * w + h * h).sqrt() / 2.0;
            root.radial_gradient([0.5, 0.5], r, stops)
        }
        b @ (Background::Image { .. } | Background::Video { .. }) => {
            root = root.fill(b.base_color().to_color());
            if let (Some(m), Some(img)) = (b.media(), &scene.image) {
                let fit = match m.fit {
                    ImageFit::Cover => SurfaceFit::Fill,
                    ImageFit::Contain => SurfaceFit::Fit,
                    ImageFit::Stretch => SurfaceFit::Stretch,
                };
                root = root.child(el().absolute(0.0, 0.0).size(w, h).pixels_fit(&img.pixels, fit));
                let dim = (1.0 - m.brightness.clamp(0.0, 1.0)) * 255.0;
                if dim >= 1.0 {
                    root = root.child(el().absolute(0.0, 0.0).size(w, h).fill(Rgba([0, 0, 0, dim as u8]).to_color()));
                }
                if let Some(t) = m.tint {
                    root = root.child(el().absolute(0.0, 0.0).size(w, h).fill(t.to_color()));
                }
            }
            root
        }
    }
}

fn text_el(b: &TextBox, scale: f32, mark_color: Option<Rgba>) -> El {
    let mut spans = b.style.spans(&b.text.marks);
    if let Some(c) = mark_color {
        spans = spans.into_iter().map(|s| s.color(c.to_color())).collect();
    }
    let mut t = rich(b.text.text.clone(), spans)
        .font(b.style.text_style())
        .color(b.spec.color.to_color())
        .wrap()
        .w(b.rect.w)
        .align(match b.spec.align {
            TextAlign::Left | TextAlign::Justify => Align::Start,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::End,
        });
    if b.spec.align == TextAlign::Justify {
        t = t.justify();
    }
    if let Some(s) = b.spec.shadow {
        t = t.text_shadow(s.dx * scale, s.dy * scale, s.blur * scale, s.color.to_color());
    }
    if let Some(o) = b.spec.outline {
        t = t.text_stroke(o.width * scale, o.color.to_color());
    }
    // Region box clips, so even an unfittable text at the floor never leaves its region.
    el().absolute(b.rect.x, b.rect.y)
        .size(b.rect.w, b.rect.h)
        .clip_rounded(0.0)
        .child(t.absolute(0.0, b.text_y() - b.rect.y))
}

/// Build the element tree for a laid-out scene.
pub fn build(scene: &ProgramScene, l: &SceneLayout) -> El {
    let (w, h) = (scene.width as f32, scene.height as f32);
    let scale = l.geometry.scale;
    let mut root = el().size(w, h).instant_changes();
    root = match scene.backdrop {
        Backdrop::Transparent => root,
        Backdrop::Black => root.fill(Rgba::BLACK.to_color()),
        Backdrop::Theme => background(root, scene, w, h),
    };
    for (r, p) in [l.plate, l.reference_plate].into_iter().flatten() {
        root = root.child(el().absolute(r.x, r.y).size(r.w, r.h).radius(p.radius * scale).fill(p.color.to_color()));
    }
    let marks = scene.theme.verse_numbers.color;
    for b in [&l.reference, &l.primary, &l.secondary].into_iter().flatten() {
        root = root.child(text_el(b, scale, marks));
    }
    if let Some(v) = scene.stamp {
        let block = STAMP_BLOCK * scale;
        let mut stamp = row().absolute(0.0, 0.0);
        for bit in 0..STAMP_BITS {
            let on = (v >> bit) & 1 == 1;
            stamp = stamp.child(el().size(block, block).fill(if on { Rgba::WHITE } else { Rgba::BLACK }.to_color()));
        }
        root = root.child(stamp);
    }
    root
}

/// Decode a probe stamp from RGBA rows (`stride` bytes per row) of a `height`-line frame.
pub fn decode_stamp(rgba: &[u8], stride: usize, height: u32) -> Option<u16> {
    // Block centres in fractional pixels, exactly as drawn: truncating the block size first
    // drifts off the block for the high bits when it is not a whole number of pixels.
    let block = STAMP_BLOCK * height as f32 / 1080.0;
    let y = (block / 2.0) as usize;
    let mut v = 0u16;
    for bit in 0..STAMP_BITS {
        let x = ((bit as f32 + 0.5) * block) as usize;
        let i = y * stride + x * 4;
        let px = rgba.get(i..i + 3)?;
        let luma = (px[0] as u32 + px[1] as u32 + px[2] as u32) / 3;
        if luma > 128 {
            v |= 1 << bit;
        }
    }
    Some(v)
}
