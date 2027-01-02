//! Program themes as data (OUT-70..73). Every length is in pixels at a 1080-line frame and is
//! scaled by `frame_height / 1080` when composed, so one theme serves 720p, 1080p and 4K.

use serde::{Deserialize, Serialize};

/// Current theme document version.
pub const SCHEMA_VERSION: u32 = 1;
/// The newest one this version can read. Only a theme that needs it is written with it, so that
/// an older Rhema can still use all the others.
pub const NEWEST_SCHEMA: u32 = VIDEO_SCHEMA;
const VIDEO_SCHEMA: u32 = 2;

/// An sRGB colour with straight alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const BLACK: Rgba = Rgba([0, 0, 0, 255]);
    pub const WHITE: Rgba = Rgba([255, 255, 255, 255]);
    pub const TRANSPARENT: Rgba = Rgba([0, 0, 0, 0]);

    /// `0xRRGGBB`, opaque.
    pub const fn rgb(hex: u32) -> Rgba {
        Rgba([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255])
    }
    /// `0xRRGGBBAA`.
    pub const fn rgba_hex(hex: u32) -> Rgba {
        Rgba([(hex >> 24) as u8, (hex >> 16) as u8, (hex >> 8) as u8, hex as u8])
    }
    pub fn to_color(self) -> rune::Color {
        let [r, g, b, a] = self.0;
        rune::Color::srgba_u8(r, g, b, a)
    }
}

/// How an image background fills the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
    Stretch,
}

/// Frame background (OUT-14).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Background {
    Transparent,
    Solid { color: Rgba },
    /// CSS-style angle in degrees (`180` = top to bottom), 2–8 stops at `0.0..=1.0`.
    Linear { angle_deg: f32, stops: Vec<(f32, Rgba)> },
    /// Centred radial gradient reaching the frame corners at `1.0`.
    Radial { stops: Vec<(f32, Rgba)> },
    /// An image from the asset store (by SHA-256 asset id), dimmed by `brightness` (`1.0` = as
    /// is) and optionally tinted. Falls back to `fallback` until the asset resolves (OUT-16).
    Image { asset: String, fit: ImageFit, brightness: f32, tint: Option<Rgba>, fallback: Rgba },
    /// A video or animated GIF, looping without sound; the rest is as for `Image`. `source` is
    /// the operator's own file, kept only while Rhema has no copy of it (the disk was full).
    Video {
        asset: String,
        fit: ImageFit,
        brightness: f32,
        tint: Option<Rgba>,
        fallback: Rgba,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
}

/// What an image and a video background have in common.
#[derive(Clone, Copy, Debug)]
pub struct Media<'a> {
    pub asset: &'a str,
    pub fit: ImageFit,
    pub brightness: f32,
    pub tint: Option<Rgba>,
    pub fallback: Rgba,
}

/// [`Media`], to change.
pub struct MediaMut<'a> {
    pub fit: &'a mut ImageFit,
    pub brightness: &'a mut f32,
    pub tint: &'a mut Option<Rgba>,
    pub fallback: &'a mut Rgba,
}

impl Background {
    /// The colour shown where nothing else is drawn; used for checks and fallbacks.
    pub fn base_color(&self) -> Rgba {
        match self {
            Background::Transparent => Rgba::TRANSPARENT,
            Background::Solid { color } => *color,
            Background::Linear { stops, .. } | Background::Radial { stops } => stops.first().map_or(Rgba::BLACK, |s| s.1),
            Background::Image { fallback, .. } | Background::Video { fallback, .. } => *fallback,
        }
    }

    /// The image or video, if that is what this is.
    pub fn media(&self) -> Option<Media<'_>> {
        match self {
            Background::Image { asset, fit, brightness, tint, fallback } | Background::Video { asset, fit, brightness, tint, fallback, .. } => {
                Some(Media { asset, fit: *fit, brightness: *brightness, tint: *tint, fallback: *fallback })
            }
            _ => None,
        }
    }
    pub fn media_mut(&mut self) -> Option<MediaMut<'_>> {
        match self {
            Background::Image { fit, brightness, tint, fallback, .. } | Background::Video { fit, brightness, tint, fallback, .. } => {
                Some(MediaMut { fit, brightness, tint, fallback })
            }
            _ => None,
        }
    }
    /// The asset id of the file this draws, once one is chosen.
    pub fn asset(&self) -> Option<&str> {
        self.media().map(|m| m.asset).filter(|a| !a.is_empty())
    }
    /// The asset id of the video, once one is chosen.
    pub fn video(&self) -> Option<&str> {
        matches!(self, Background::Video { .. }).then(|| self.asset()).flatten()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextShadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub color: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextOutline {
    pub width: f32,
    pub color: Rgba,
}

/// One text element's style (OUT-71).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextSpec {
    /// Font family name (or CSS family list); `None` is [`crate::fonts::DEFAULT`].
    pub family: Option<String>,
    /// Size in px at 1080 lines (the maximum; fitting only shrinks).
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    /// Line height as a multiple of the size; `0` uses the font default (1.25).
    pub line_height: f32,
    /// Extra letter spacing in px at 1080 lines.
    pub tracking: f32,
    pub color: Rgba,
    pub align: TextAlign,
    pub valign: VAlign,
    pub shadow: Option<TextShadow>,
    pub outline: Option<TextOutline>,
    pub uppercase: bool,
}

impl TextSpec {
    pub fn new(size: f32, weight: f32, color: Rgba) -> Self {
        TextSpec {
            family: None,
            size,
            weight,
            italic: false,
            line_height: 1.25,
            tracking: 0.0,
            color,
            align: TextAlign::Center,
            valign: VAlign::Center,
            shadow: None,
            outline: None,
            uppercase: false,
        }
    }
}

/// Secondary-language style: every field inherits from the primary until overridden (OUT-10).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextOverride {
    pub family: Option<Option<String>>,
    pub size: Option<f32>,
    pub weight: Option<f32>,
    pub italic: Option<bool>,
    pub line_height: Option<f32>,
    pub tracking: Option<f32>,
    pub color: Option<Rgba>,
    pub align: Option<TextAlign>,
    pub valign: Option<VAlign>,
    pub shadow: Option<Option<TextShadow>>,
    pub outline: Option<Option<TextOutline>>,
    pub uppercase: Option<bool>,
}

impl TextOverride {
    /// The effective style: `base` with every set field replaced.
    pub fn resolve(&self, base: &TextSpec) -> TextSpec {
        TextSpec {
            family: self.family.clone().unwrap_or_else(|| base.family.clone()),
            size: self.size.unwrap_or(base.size),
            weight: self.weight.unwrap_or(base.weight),
            italic: self.italic.unwrap_or(base.italic),
            line_height: self.line_height.unwrap_or(base.line_height),
            tracking: self.tracking.unwrap_or(base.tracking),
            color: self.color.unwrap_or(base.color),
            align: self.align.unwrap_or(base.align),
            valign: self.valign.unwrap_or(base.valign),
            shadow: self.shadow.unwrap_or(base.shadow),
            outline: self.outline.unwrap_or(base.outline),
            uppercase: self.uppercase.unwrap_or(base.uppercase),
        }
    }
}

/// A plate (surface) drawn behind the text block (OUT-73). Text fits inside the deflated box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plate {
    pub color: Rgba,
    /// Corner radius, 0–80 px.
    pub radius: f32,
    /// Inner padding, 0–120 px.
    pub padding: f32,
}

/// Insets as fractions of the frame (title-safe 90 % ≈ 0.05 each side).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Insets {
    pub const fn uniform(f: f32) -> Self {
        Insets { left: f, top: f, right: f, bottom: f }
    }
}

/// Where the text block sits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayoutKind {
    /// The text block fills the safe area.
    FullScreen,
    /// A band along the bottom of the safe area, `band_height` of its height.
    LowerThird { band_height: f32 },
    /// Every element placed by hand (OUT-72 `free`).
    Free(FreeBoxes),
}

/// A box in fractions of the frame, so one theme serves every output size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FracRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FracRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> FracRect {
        FracRect { x, y, w, h }
    }
    /// The smallest box holding both.
    pub fn union(self, o: FracRect) -> FracRect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        FracRect { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y }
    }
}

/// Where each element sits in a hand-placed layout. Plate padding does not apply: the verse and
/// reference boxes are placed directly.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreeBoxes {
    /// The plate behind the text.
    pub text_box: FracRect,
    pub reference: FracRect,
    pub verse: FracRect,
    /// The second language's own box. Without one it shares `verse` as [`DualSpec`] says; with
    /// one, a verse in a single language uses both boxes together.
    #[serde(default)]
    pub second: Option<FracRect>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefPosition {
    #[default]
    Above,
    Below,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DualArrangement {
    /// Primary above secondary.
    #[default]
    Stacked,
    /// Primary left, secondary right.
    SideBySide,
}

/// Dual-language regions (OUT-10).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DualSpec {
    /// Primary's share of the body, clamped to 0.1–0.9.
    pub primary_share: f32,
    /// Gap between the regions, px at 1080.
    pub gap: f32,
    pub arrangement: DualArrangement,
}

/// What happens when the body does not fit at the minimum size (OUT-06).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverflowPolicy {
    /// Split into balanced pages.
    #[default]
    Page,
    /// Keep one page and shrink below the minimum, down to the floor ("fit long verses to one page").
    Shrink,
}

/// How the picture goes from one thing to the next: verses, parts, Clear and Black (OUT-13).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Transition {
    /// At once.
    #[default]
    Cut,
    /// One picture melts into the other over `ms`.
    Fade { ms: u32 },
}

/// The longest fade, in milliseconds.
pub const FADE_MAX: u32 = 1000;

impl Transition {
    pub fn is_cut(&self) -> bool {
        *self == Transition::Cut
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerseNumbers {
    /// Show inline numbers for multi-verse ranges (OUT-09). Single verses never show one.
    pub show: bool,
    /// Number size relative to the body size.
    pub scale: f32,
    pub color: Option<Rgba>,
}

/// A program theme (OUT-70).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    /// Bumped on every save; the compositor re-renders when it changes (OUT-55).
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub builtin: bool,
    pub background: Background,
    pub layout: LayoutKind,
    pub safe_area: Insets,
    pub plate: Option<Plate>,
    /// A box of its own for the reference (OUT-73a). It hugs the reference, outside the text box.
    #[serde(default)]
    pub reference_plate: Option<Plate>,
    pub primary: TextSpec,
    #[serde(default)]
    pub secondary: TextOverride,
    pub reference: TextSpec,
    pub reference_position: RefPosition,
    /// Gap between reference and body, px at 1080.
    pub reference_gap: f32,
    pub show_translation: bool,
    /// The reference stops at the chapter, and every verse starts with its number. Left out of the
    /// file when off; like [`Theme::transition`] it needs no newer [`NEWEST_SCHEMA`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_verse: bool,
    pub dual: DualSpec,
    pub overflow: OverflowPolicy,
    /// Minimum body size as a fraction of `primary.size` before paging (default 0.6).
    pub min_font_pct: f32,
    /// Absolute floor for any body size, px at 1080 (default 24).
    pub floor_px: f32,
    pub verse_numbers: VerseNumbers,
    /// Left out of the file when it is a cut. It needs no newer [`NEWEST_SCHEMA`]: a Rhema that
    /// does not know it shows the theme as it always did.
    #[serde(default, skip_serializing_if = "Transition::is_cut")]
    pub transition: Transition,
}

/// Theme id of the default full-screen built-in.
pub const CLASSIC_DARK: &str = "builtin.classic-dark";
pub const MODERN_LIGHT: &str = "builtin.modern-light";
pub const LOWER_THIRDS: &str = "builtin.lower-thirds";
/// Id of the safe fallback theme used when a theme cannot be rendered (OUT-17).
pub const SAFE: &str = "builtin.safe";

impl Theme {
    /// The version to write this theme with: the oldest that can show it.
    pub fn schema(&self) -> u32 {
        if matches!(self.background, Background::Video { .. }) { VIDEO_SCHEMA } else { SCHEMA_VERSION }
    }

    fn base(id: &str, name: &str, background: Background, primary: TextSpec, reference: TextSpec) -> Theme {
        Theme {
            schema_version: SCHEMA_VERSION,
            id: id.into(),
            name: name.into(),
            rev: 1,
            builtin: true,
            background,
            layout: LayoutKind::FullScreen,
            safe_area: Insets::uniform(0.05),
            plate: None,
            reference_plate: None,
            primary,
            secondary: TextOverride::default(),
            reference,
            reference_position: RefPosition::Above,
            reference_gap: 28.0,
            show_translation: true,
            hide_verse: false,
            dual: DualSpec { primary_share: 0.5, gap: 24.0, arrangement: DualArrangement::Stacked },
            overflow: OverflowPolicy::Page,
            min_font_pct: 0.6,
            floor_px: 24.0,
            verse_numbers: VerseNumbers { show: true, scale: 0.6, color: None },
            transition: Transition::Cut,
        }
    }

    /// Navy gradient, sans body, reference above, centred.
    pub fn classic_dark() -> Theme {
        let mut body = TextSpec::new(72.0, 500.0, Rgba::WHITE);
        body.line_height = 1.3;
        body.shadow = Some(TextShadow { dx: 0.0, dy: 2.0, blur: 6.0, color: Rgba::rgba_hex(0x0000_0099) });
        let reference = TextSpec::new(40.0, 600.0, Rgba::rgb(0xc8d2ff));
        let bg = Background::Linear { angle_deg: 180.0, stops: vec![(0.0, Rgba::rgb(0x101a3a)), (1.0, Rgba::rgb(0x060912))] };
        Theme::base(CLASSIC_DARK, "Classic Dark", bg, body, reference)
    }

    /// Light solid background, dark text.
    pub fn modern_light() -> Theme {
        let body = TextSpec::new(68.0, 500.0, Rgba::rgb(0x15171c));
        let reference = TextSpec::new(38.0, 600.0, Rgba::rgb(0x4a5568));
        Theme::base(MODERN_LIGHT, "Modern Light", Background::Solid { color: Rgba::rgb(0xf4f2ee) }, body, reference)
    }

    /// Transparent frame, dark plate in a bottom band, for keyed NDI outputs.
    /// The verse in a dark box, with the reference in a small box of its own above its left edge.
    pub fn lower_thirds() -> Theme {
        let mut body = TextSpec::new(46.0, 500.0, Rgba::WHITE);
        body.align = TextAlign::Left;
        body.line_height = 1.25;
        let mut reference = TextSpec::new(30.0, 700.0, Rgba::rgb(0x14101f));
        reference.align = TextAlign::Left;
        let mut t = Theme::base(LOWER_THIRDS, "Lower Thirds", Background::Transparent, body, reference);
        t.layout = LayoutKind::LowerThird { band_height: 0.36 };
        t.safe_area = Insets { left: 0.05, top: 0.05, right: 0.05, bottom: 0.06 };
        t.plate = Some(Plate { color: Rgba::rgba_hex(0x0a0810d9), radius: 18.0, padding: 32.0 });
        t.reference_plate = Some(Plate { color: Rgba::rgb(0xffd479), radius: 12.0, padding: 20.0 });
        t.reference_gap = 10.0;
        t.min_font_pct = 0.85;
        t.dual.arrangement = DualArrangement::SideBySide;
        t
    }

    /// Solid black, sans, white text: the fallback when a theme cannot render (OUT-17).
    pub fn safe() -> Theme {
        let mut t = Theme::base(SAFE, "Safe", Background::Solid { color: Rgba::BLACK }, TextSpec::new(64.0, 500.0, Rgba::WHITE), TextSpec::new(36.0, 600.0, Rgba::WHITE));
        t.show_translation = true;
        t
    }

    pub fn builtins() -> Vec<Theme> {
        vec![Theme::classic_dark(), Theme::modern_light(), Theme::lower_thirds()]
    }

    /// The secondary-language style after inheritance.
    pub fn secondary_spec(&self) -> TextSpec {
        self.secondary.resolve(&self.primary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_inherits_until_overridden() {
        let mut t = Theme::classic_dark();
        assert_eq!(t.secondary_spec(), t.primary);
        t.secondary.color = Some(Rgba::rgb(0xffd479));
        t.secondary.italic = Some(true);
        let s = t.secondary_spec();
        assert_eq!(s.color, Rgba::rgb(0xffd479));
        assert!(s.italic);
        assert_eq!(s.size, t.primary.size, "unset fields follow the primary");
        t.primary.size = 90.0;
        assert_eq!(t.secondary_spec().size, 90.0, "inheritance is live, not copy-on-create");
    }

    #[test]
    fn themes_round_trip_as_json() {
        for t in Theme::builtins() {
            let j = serde_json::to_string(&t).unwrap();
            let back: Theme = serde_json::from_str(&j).unwrap();
            assert_eq!(back, t);
        }
    }

    #[test]
    fn a_theme_saved_before_there_were_fades_cuts() {
        let old = serde_json::to_string(&Theme::classic_dark()).unwrap();
        assert!(!old.contains("transition"), "and a theme that cuts is still written as it was");
        assert_eq!(serde_json::from_str::<Theme>(&old).unwrap().transition, Transition::Cut);
        let fades = Theme { transition: Transition::Fade { ms: 400 }, ..Theme::classic_dark() };
        assert_eq!(fades.schema(), SCHEMA_VERSION, "an older Rhema can still use it");
        assert_eq!(serde_json::from_str::<Theme>(&serde_json::to_string(&fades).unwrap()).unwrap(), fades);
    }
}
