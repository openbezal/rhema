//! The Nave look (08-design-system §1–5, "Nave decisions"): colour tokens, type scale, spacing,
//! radii and control sizes. Views read only these names; no hex value appears outside this file
//! (DS-38).

use rune::tok::{Family, TextStyle};
use std::sync::LazyLock;

use rune::Color;

/// UI face (Instrument Sans, OFL) and scripture face (Newsreader, OFL), bundled so nothing loads
/// over the network (DS-06). The outputs are drawn with the same files.
pub use rhema_program::fonts::{FAMILIES, FONTS};
pub const SCRIPTURE: Family = Family::Named("Newsreader");

/// Every Nave colour token (DS-01). `live` is used only for the DS-02 list.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub bg: Color,
    pub zone: Color,
    pub zone2: Color,
    pub well: Color,
    pub raise: Color,
    pub hover: Color,
    pub line: Color,
    pub ink: Color,
    pub soft: Color,
    pub mute: Color,
    pub accent: Color,
    pub accent_ink: Color,
    pub sel: Color,
    pub mark: Color,
    /// Fill for LIVE and the monitor outline.
    pub live: Color,
    /// Text and dots that mean "on air" on dark surfaces.
    pub live_text: Color,
    pub live_ink: Color,
    /// `live` at 10 % (on-air detection) and 9 % (Live display block).
    pub live_tint: Color,
    pub live_tint_soft: Color,
    pub ok: Color,
    pub warn: Color,
    /// Destructive / non-live errors; must differ from `live`.
    pub danger: Color,
    pub primary_from: Color,
    pub primary_to: Color,
    pub primary_ink: Color,
    pub dot: Color,
    /// `ink` at 18 %: meter bars at rest.
    pub meter_off: Color,
    /// `ink` at 10 %: pressed overlay.
    pub pressed: Color,
    /// `ink` at 7 %: neutral button top highlight.
    pub highlight: Color,
    pub drop: Color,
    pub seg_shadow: Color,
    /// Dialog scrim.
    pub scrim: Color,
    /// Monitor background stops (`screen`).
    pub screen_base: Color,
    pub screen_rose: Color,
    pub screen_blue: Color,
    pub screen_green: Color,
    /// The squares behind a see-through theme, in the operator window only (OUT-81).
    pub checker_a: Color,
    pub checker_b: Color,
    /// Alignment guides and safe-area lines over a theme being edited: visible on any theme.
    pub guide: Color,
    pub guide_edge: Color,
    /// Window atmosphere (`atmos`).
    pub atmos_rose: Color,
    pub atmos_blue: Color,
    pub atmos_green: Color,
}

/// The Nave tokens. `Color` decodes sRGB at runtime, so the table is built once on first use.
pub static NAVE: LazyLock<Tokens> = LazyLock::new(|| Tokens {
    bg: hex(0x121014ff),
    zone: hex(0xffffff04),
    zone2: hex(0xffffff07),
    well: hex(0xffffff0a),
    raise: hex(0x25202aff),
    hover: hex(0x2d2733ff),
    line: hex(0xffffff0b),
    ink: hex(0xf2eef4ff),
    soft: hex(0xc3bcc8ff),
    mute: hex(0x857d8cff),
    accent: hex(0x7aa2ffff),
    accent_ink: hex(0x0b1020ff),
    sel: hex(0x7aa2ff18),
    mark: hex(0x7aa2ff24),
    live: hex(0xd9304fff),
    live_text: hex(0xff6b85ff),
    live_ink: hex(0xffffffff),
    live_tint: hex(0xd9304f1a),
    live_tint_soft: hex(0xd9304f17),
    ok: hex(0x3ed6a0ff),
    warn: hex(0xffb84dff),
    danger: hex(0xff9a3cff),
    primary_from: hex(0x7aa2ffff),
    primary_to: hex(0xa77bffff),
    primary_ink: hex(0x0b1020ff),
    dot: hex(0x2c2630ff),
    meter_off: hex(0xf2eef42e),
    pressed: hex(0xf2eef41a),
    highlight: hex(0xf2eef412),
    drop: hex(0x00000033),
    seg_shadow: hex(0x00000022),
    scrim: hex(0x0000008c),
    screen_base: hex(0x0d0b10ff),
    screen_rose: hex(0x7a1f3aff),
    screen_blue: hex(0x1f3f7aff),
    screen_green: hex(0x1f6a52ff),
    checker_a: hex(0x2a272eff),
    checker_b: hex(0x34303aff),
    guide: hex(0x7aa2ffff),
    guide_edge: hex(0x0000008c),
    atmos_rose: hex(0x7a1f3a34),
    atmos_blue: hex(0x1f3f7a34),
    atmos_green: hex(0x1f6a522c),
});

/// The placeholder program look drawn in the monitors until the compositor frame lands
/// (04-outputs). Output theme colours, not operator tokens.
pub mod program {
    use super::hex;
    use rune::Color;
    pub fn plate() -> Color {
        hex(0x0b0f1fd9)
    }
    pub fn text() -> Color {
        hex(0xf3f1eaff)
    }
    pub fn label() -> Color {
        hex(0xc9cff5ff)
    }
}

fn hex(rgba: u32) -> Color {
    Color::srgba(rgba)
}

/// Type scale (08 §2). Sizes outside this table need a design-system change (DS-07).
pub mod ty {
    use super::{SCRIPTURE, TextStyle};
    pub const BASE: TextStyle = TextStyle::new(13.0, 400.0).lh(13.0 * 1.45);
    pub const BASE_MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).lh(13.0 * 1.45);
    pub const BASE_STRONG: TextStyle = TextStyle::new(13.0, 600.0).lh(13.0 * 1.45);
    pub const ZONE_TITLE: TextStyle = TextStyle::new(14.0, 600.0);
    pub const BRAND: TextStyle = TextStyle::new(14.0, 600.0);
    pub const DETECTION_REF: TextStyle = TextStyle::new(13.5, 600.0);
    pub const SMALL_BUTTON: TextStyle = TextStyle::new(12.5, 500.0);
    pub const STATE_BUTTON: TextStyle = TextStyle::new(13.0, 600.0).tracking(0.13);
    pub const META: TextStyle = TextStyle::new(12.0, 400.0).features("'tnum' 1");
    pub const META_STRONG: TextStyle = TextStyle::new(12.0, 600.0).features("'tnum' 1");
    pub const CONFIDENCE: TextStyle = TextStyle::new(12.0, 600.0).features("'tnum' 1");
    pub const BADGE: TextStyle = TextStyle::new(11.5, 600.0);
    pub const VERSE_NUMBER: TextStyle = TextStyle::new(11.5, 600.0).lh(23.0).features("'tnum' 1");
    pub const LIVE_HEADING: TextStyle = TextStyle::new(12.5, 600.0);
    pub const TRANSCRIPT: TextStyle = TextStyle::new(14.0, 400.0).lh(14.0 * 1.7);
    pub const SCRIPTURE_DETECTION: TextStyle = TextStyle::new(14.0, 400.0)
        .family(SCRIPTURE)
        .lh(14.0 * 1.45);
    pub const SCRIPTURE_LIST: TextStyle =
        TextStyle::new(15.0, 400.0).family(SCRIPTURE).lh(15.0 * 1.5);
    pub const SCRIPTURE_LIVE: TextStyle = TextStyle::new(16.0, 400.0)
        .family(SCRIPTURE)
        .lh(16.0 * 1.45);
    /// Placeholder program text inside the monitors.
    pub const PROGRAM_LABEL: TextStyle = TextStyle::new(9.5, 600.0).lh(9.5);
    pub const PROGRAM_TEXT: TextStyle = TextStyle::new(12.0, 400.0)
        .family(SCRIPTURE)
        .lh(12.0 * 1.35);
}

/// Spacing (08 §3): 8 px grid, 16 px content inset.
pub mod sp {
    pub const S1: f32 = 4.0;
    pub const S2: f32 = 8.0;
    pub const S3: f32 = 12.0;
    pub const S4: f32 = 16.0;
    pub const S5: f32 = 20.0;
    pub const TOP_BAR: f32 = 56.0;
    pub const ZONE_HEADER: f32 = 48.0;
    pub const LISTEN_BAR: f32 = 40.0;
    pub const ROW_PAD_Y: f32 = 10.0;
    pub const GUTTER: f32 = 24.0;
    pub const ICON: f32 = 16.0;
}

/// Radii (08 §4).
pub mod r {
    pub const XS: f32 = 5.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 10.0;
    pub const LG: f32 = 13.0;
    pub const ZONE: f32 = 16.0;
}

/// Control heights (08 §5).
pub mod h {
    pub const BUTTON: f32 = 34.0;
    pub const BUTTON_SMALL: f32 = 28.0;
    pub const STATE_ITEM: f32 = 32.0;
    pub const SEGMENT: f32 = 28.0;
    pub const PRODUCT_SEGMENT: f32 = 30.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_label_and_text_tokens_are_legible() {
        let t = *NAVE;
        let surface = t.bg;
        assert!(
            t.live_ink.contrast(t.live) >= 4.5,
            "LIVE label on live fill"
        );
        assert!(t.ink.contrast(surface) >= 7.0);
        assert!(t.soft.contrast(surface) >= 4.5);
        assert!(t.live_text.contrast(surface) >= 4.5);
        assert!(t.ok.contrast(surface) >= 4.5 && t.warn.contrast(surface) >= 4.5);
        assert_ne!(t.danger, t.live, "danger must not be live red (08 §1)");
    }
}
