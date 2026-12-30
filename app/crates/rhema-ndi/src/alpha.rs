//! Alpha handling per output (OUT-03/04).
//!
//! Rune's offscreen readback is **straight** sRGB RGBA8 (spike S1), so the compositor's internal
//! frame is straight, not premultiplied as OUT-03 first assumed. Each Look converts once per
//! frame (never per sink):
//!
//! - `Straight` — pass-through (the NDI default: the SDK specifies RGBA/BGRA as straight alpha).
//! - `Premultiplied` — `rgb = round(rgb · a / 255)`, alpha kept.
//! - `None` — composite over opaque black (`rgb · a / 255`), then `a = 255`; never "force alpha",
//!   which would brighten anti-aliased edges.

/// How an output carries alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AlphaMode {
    /// Opaque output: composited over black, alpha 255.
    None,
    /// Straight (unassociated) alpha; NDI default.
    #[default]
    Straight,
    /// Premultiplied (associated) alpha, for receivers keyed that way.
    Premultiplied,
}

impl AlphaMode {
    /// Whether this output is keyed (carries transparency downstream).
    pub fn is_keyed(self) -> bool {
        !matches!(self, AlphaMode::None)
    }
}

#[inline]
fn mul(c: u8, a: u8) -> u8 {
    // round(c * a / 255) exactly, without division.
    let t = c as u32 * a as u32 + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// Convert a straight-alpha RGBA8 buffer in place to `mode`.
pub fn from_straight_in_place(rgba: &mut [u8], mode: AlphaMode) {
    match mode {
        AlphaMode::Straight => {}
        AlphaMode::Premultiplied => {
            for [r, g, b, a] in rgba.as_chunks_mut::<4>().0 {
                if *a != 255 {
                    *r = mul(*r, *a);
                    *g = mul(*g, *a);
                    *b = mul(*b, *a);
                }
            }
        }
        AlphaMode::None => {
            for [r, g, b, a] in rgba.as_chunks_mut::<4>().0 {
                if *a != 255 {
                    *r = mul(*r, *a);
                    *g = mul(*g, *a);
                    *b = mul(*b, *a);
                    *a = 255;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(px: [u8; 4], mode: AlphaMode) -> [u8; 4] {
        let mut b = px.to_vec();
        from_straight_in_place(&mut b, mode);
        [b[0], b[1], b[2], b[3]]
    }

    #[test]
    fn half_alpha_white_edge_per_spec() {
        // OUT acceptance: straight reads [255,255,255,128]; premultiplied reads [128,128,128,128].
        let edge = [255, 255, 255, 128];
        assert_eq!(conv(edge, AlphaMode::Straight), [255, 255, 255, 128]);
        assert_eq!(conv(edge, AlphaMode::Premultiplied), [128, 128, 128, 128]);
        assert_eq!(conv(edge, AlphaMode::None), [128, 128, 128, 255]);
    }

    #[test]
    fn transparent_and_opaque_extremes() {
        assert_eq!(conv([10, 20, 30, 0], AlphaMode::Premultiplied), [0, 0, 0, 0]);
        assert_eq!(conv([10, 20, 30, 0], AlphaMode::None), [0, 0, 0, 255]);
        assert_eq!(conv([10, 20, 30, 255], AlphaMode::None), [10, 20, 30, 255]);
        assert_eq!(conv([10, 20, 30, 255], AlphaMode::Premultiplied), [10, 20, 30, 255]);
    }

    #[test]
    fn mul_is_exact_rounding() {
        for c in 0..=255u32 {
            for a in 0..=255u32 {
                let want = ((c * a) as f64 / 255.0).round() as u8;
                assert_eq!(mul(c as u8, a as u8), want, "c={c} a={a}");
            }
        }
    }
}
