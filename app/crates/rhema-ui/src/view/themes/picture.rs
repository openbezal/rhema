//! Real theme pictures at any size: the program's own elements laid out on the full frame and
//! scaled down, so line breaks and proportions are the output's (OUT-81).

use std::sync::{Arc, LazyLock};

use rhema_program::theme::Background;
use rhema_program::{ProgramScene, Theme, scene_el};
use rune::{El, Pixels, el, memo};

use super::sample::{FRAME, Sample};
use crate::AppState;
use crate::theme::CHECKER as CHECKER_RGBA;

/// Squares behind a see-through theme, 64 across the frame.
static CHECKER: LazyLock<Pixels> = LazyLock::new(|| {
    const SQUARE: u32 = 20;
    let (w, h) = (64 * SQUARE, 36 * SQUARE);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&CHECKER_RGBA[((x / SQUARE + y / SQUARE) % 2) as usize]);
        }
    }
    Pixels::from_rgba(w, h, px)
});

/// `scene` drawn `w` points wide.
pub fn picture(scene: &ProgramScene, w: f32, radius: f32) -> El {
    let hgt = w * FRAME.1 / FRAME.0;
    let mut root = el().size(w, hgt).radius(radius).clip_rounded(radius).inert().instant_changes();
    if matches!(scene.theme.background, Background::Transparent) {
        root = root.child(el().absolute(0.0, 0.0).size(w, hgt).pixels(&CHECKER));
    }
    root.child(scene_el(scene).absolute(0.0, 0.0).origin(0.0, 0.0).scale(w / FRAME.0))
}

/// [`image_of`], but moving when it is the video that plays on the builder's canvas.
pub(super) fn moving_image_of(s: &AppState, theme: &Theme) -> Option<Pixels> {
    let playing = theme.background.video().and_then(|v| s.services.themes.playing(v));
    playing.or_else(|| image_of(s, theme))
}

/// The background image `theme` needs, or the first picture of its video, if it is here.
pub fn image_of(s: &AppState, theme: &Theme) -> Option<Pixels> {
    s.services.themes.image(theme.background.asset()?)
}

/// A picture that is only rebuilt when `version` (or its size) changes: laying out a verse
/// shapes its text several times.
pub fn thumb(s: &AppState, key: String, theme: &Arc<Theme>, version: u64, sample: Sample, w: f32, radius: f32) -> El {
    let image = image_of(s, theme);
    let ver = (version, theme.rev, theme.id.clone(), sample, w.to_bits(), image.is_some());
    memo(key, ver, || picture(&sample.scene(theme, 0, image).0, w, radius))
}
