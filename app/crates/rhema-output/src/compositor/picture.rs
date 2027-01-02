//! Pictures without words, filled on the CPU: Clear and Black never depend on the graphics
//! device, a theme, or text layout.

use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use rhema_ndi::AlphaMode;
use rhema_program::theme::Background;
use rhema_program::view::{STAMP_BITS, STAMP_BLOCK};
use rhema_program::{Backdrop, ProgramScene, Rgba};

/// The one colour that is exactly this scene's picture, if it has one.
pub(crate) fn flat_colour(scene: &ProgramScene) -> Option<Rgba> {
    if scene.text.is_some() {
        return None;
    }
    match scene.backdrop {
        Backdrop::Transparent => Some(Rgba::TRANSPARENT),
        Backdrop::Black => Some(Rgba::BLACK),
        Backdrop::Theme => match &scene.theme.background {
            Background::Transparent => Some(Rgba::TRANSPARENT),
            Background::Solid { color } => Some(*color),
            _ => None,
        },
    }
}

/// The nearest single colour to a wordless scene, for when it cannot be drawn.
pub(crate) fn nearest_colour(scene: &ProgramScene) -> Rgba {
    flat_colour(scene).unwrap_or_else(|| scene.theme.background.base_color())
}

/// `width × height` straight-alpha RGBA of one colour, with the probe stamp if asked for.
pub(crate) fn fill(width: u32, height: u32, colour: Rgba, stamp: Option<u16>) -> Vec<u8> {
    let mut px = colour.0.repeat(width as usize * height as usize);
    if let Some(v) = stamp {
        put_stamp(&mut px, width, height, v);
    }
    px
}

/// The probe stamp for `v` in the corner of a `width × height` picture.
pub(crate) fn put_stamp(px: &mut [u8], width: u32, height: u32, v: u16) {
    let block = STAMP_BLOCK * height as f32 / 1080.0;
    for y in 0..(block as usize).min(height as usize) {
        for x in 0..((block * STAMP_BITS as f32) as usize).min(width as usize) {
            let on = (v >> (x as f32 / block) as usize) & 1 == 1;
            let i = (y * width as usize + x) * 4;
            if let Some(p) = px.get_mut(i..i + 4) {
                p.copy_from_slice(&if on { Rgba::WHITE } else { Rgba::BLACK }.0);
            }
        }
    }
}

/// Straight-alpha pixels as an output of this kind is given them.
pub(crate) fn finish(mut px: Vec<u8>, opacity: u16, alpha: AlphaMode) -> Arc<[u8]> {
    fade(&mut px, opacity);
    rhema_ndi::alpha::from_straight_in_place(&mut px, alpha);
    Arc::from(px)
}

/// The one-colour pictures some output shows now, whichever compositor it belongs to.
static FLAT: Mutex<Vec<Weak<[u8]>>> = Mutex::new(Vec::new());

/// A picture of one colour, as an output of this kind is given it. When cleared, most outputs show
/// the same one: a single copy, of 8 MB at 1920×1080, then does for all of them.
pub(crate) fn flat(width: u32, height: u32, colour: Rgba, opacity: u16, alpha: AlphaMode) -> Arc<[u8]> {
    let pixel = finish(colour.0.to_vec(), opacity, alpha);
    let size = width as usize * height as usize * 4;
    let mut all = FLAT.lock();
    all.retain(|p| p.strong_count() > 0);
    // Only one-colour pictures are kept here, and never written to: their first pixel tells.
    if let Some(same) = all.iter().filter_map(Weak::upgrade).find(|p| p.len() == size && p.starts_with(&pixel)) {
        return same;
    }
    let new: Arc<[u8]> = pixel.repeat(width as usize * height as usize).into();
    all.push(Arc::downgrade(&new));
    new
}

/// Master program opacity (thousandths), on straight-alpha pixels.
pub(crate) fn fade(rgba: &mut [u8], thousandths: u16) {
    if thousandths < 1000 {
        for p in rgba.as_chunks_mut::<4>().0 {
            p[3] = ((p[3] as u32 * thousandths as u32 + 500) / 1000) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filled_picture_carries_a_readable_stamp() {
        for (w, h) in [(1920u32, 1080u32), (1280, 720), (640, 360)] {
            for v in [0u16, 1, 0x8001, 0xBEEF] {
                let px = fill(w, h, Rgba::BLACK, Some(v));
                assert_eq!(rhema_program::decode_stamp(&px, w as usize * 4, h), Some(v), "{w}x{h}");
            }
        }
    }

    #[test]
    fn outputs_of_one_colour_share_one_picture() {
        let of = |w, c, opacity, alpha| flat(w, 90, c, opacity, alpha);
        let black = of(160, Rgba::BLACK, 1000, AlphaMode::None);
        assert!(Arc::ptr_eq(&black, &of(160, Rgba::BLACK, 1000, AlphaMode::None)));
        assert_eq!(*black, *finish(fill(160, 90, Rgba::BLACK, None), 1000, AlphaMode::None));
        for (w, c, opacity, alpha) in [(80, Rgba::BLACK, 1000, AlphaMode::None), (160, Rgba::WHITE, 1000, AlphaMode::None), (160, Rgba::WHITE, 500, AlphaMode::Straight)] {
            let other = of(w, c, opacity, alpha);
            assert!(!Arc::ptr_eq(&black, &other));
            assert_eq!(*other, *finish(fill(w, 90, c, None), opacity, alpha));
        }
    }

    #[test]
    fn fade_scales_only_alpha() {
        let mut px = vec![10, 20, 30, 200];
        fade(&mut px, 500);
        assert_eq!(px, [10, 20, 30, 100]);
        fade(&mut px, 1000);
        assert_eq!(px[3], 100);
        fade(&mut px, 0);
        assert_eq!(px[3], 0);
    }
}
