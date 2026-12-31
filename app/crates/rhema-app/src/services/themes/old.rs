//! Themes the operator made in the previous Rhema, as themes of this one (DATA-71). Its files were
//! drawn on a canvas of `resolution` pixels, with the text block inside a "text area" that was
//! anchored in a "background area".

use std::path::Path;

use base64::Engine;
use rhema_program::Theme;

use rhema_program::theme::{
    Background, FracRect, FreeBoxes, ImageFit, Insets, LayoutKind, Plate, RefPosition, Rgba, TextAlign, TextOutline, TextShadow, TextSpec, Transition,
    VAlign,
};
use rhema_store::write_atomic;
use serde_json::{Map, Value};

use super::store::Asset;

/// The theme, and what could not come along with it.
pub type Converted = (Map<String, Value>, Option<String>);

/// Converts one theme and puts its picture into `images`.
pub fn convert(old: &Map<String, Value>, images: &Path) -> Result<Converted, String> {
    let whole = Value::Object(old.clone());
    let old = Old(&whole);
    let id = old.text("id").filter(|i| !i.is_empty() && !i.starts_with("builtin")).ok_or("it has no name of its own")?;
    if old.0["background"].is_null() || old.0["verseText"].is_null() || old.0["layout"].is_null() {
        return Err("it is not complete".into());
    }
    let mut lost = Vec::new();
    let (w, h) = (old.at("resolution").num("width", 1920.0).max(1.0), old.at("resolution").num("height", 1080.0).max(1.0));
    // Lengths are kept for 1080 lines.
    let px = 1080.0 / h;
    let layout = old.at("layout");

    let mut t = Theme::classic_dark();
    t.id = id.to_owned();
    t.name = old.text("name").unwrap_or("Untitled").to_owned();
    t.builtin = false;
    // Verse text never goes below this part of its size.
    t.min_font_pct = 0.85;
    t.background = background(&old.at("background"), images, &mut lost);
    let sides = layout.text("textAlign").unwrap_or("center");
    t.primary = words(&old.at("verseText"), sides, px, 1.5, &mut lost);
    t.reference = words(&old.at("reference"), sides, px, 1.5, &mut lost);
    t.reference.uppercase |= old.at("reference").yes("uppercase");
    t.reference_position = if old.at("reference").text("position") == Some("below") { RefPosition::Below } else { RefPosition::Above };
    t.reference_gap = layout.num("referenceGap", old.at("reference").num("fontSize", 40.0) * 0.5) * px;
    let numbers = old.at("verseNumbers");
    t.verse_numbers.show = numbers.yes("visible");
    t.verse_numbers.scale = numbers.num("fontSize", 20.0) / old.at("verseText").num("fontSize", 64.0).max(1.0);
    t.verse_numbers.color = numbers.text("color").and_then(color);
    t.transition = match old.at("transition").text("type") {
        None | Some("none") => Transition::Cut,
        Some(_) => Transition::Fade { ms: old.at("transition").num("duration", 300.0).clamp(0.0, 1000.0) as u32 },
    };

    // Where the old one drew: the background area on the frame, and the text area in it.
    let share = |k: &str| layout.num(k, 100.0) / 100.0;
    let area = anchored(layout.text("anchor"), share("backgroundWidth"), share("backgroundHeight"), FracRect::new(0.0, 0.0, 1.0, 1.0));
    let area = FracRect { x: area.x + layout.num("offsetX", 0.0) / w, y: area.y + layout.num("offsetY", 0.0) / h, ..area };
    let text = anchored(layout.text("anchor"), area.w * share("textAreaWidth"), area.h * share("textAreaHeight"), area);

    let pad = layout.at("padding");
    let pads = ["left", "top", "right", "bottom"].map(|k| pad.num(k, 0.0));
    let plate = |s: &Old, more: f32| {
        s.yes("enabled").then(|| {
            let mut c = s.text("color").and_then(color).unwrap_or(Rgba::BLACK);
            c.0[3] = (f32::from(c.0[3]) * s.num("opacity", 1.0).clamp(0.0, 1.0)).round() as u8;
            Plate { color: c, radius: s.num("borderRadius", 0.0) * px, padding: (s.num("padding", 0.0) + more) * px }
        })
    };
    let text_box = old.at("textBox");
    // The inner edge can only be the same on every side here; the smallest keeps the most room.
    t.plate = plate(&text_box, pads.iter().copied().fold(f32::INFINITY, f32::min));
    if t.plate.is_some() && !text_box.at("image").0.is_null() {
        lost.push("the picture in its text box");
    }
    t.reference_plate = plate(&old.at("reference").at("surface"), 0.0);
    if area.w < 0.99 || area.h < 0.99 {
        // The background covered only a part of the frame. The box behind the text stands in for it.
        let c = t.background.base_color();
        if t.plate.is_none() && c != Rgba::TRANSPARENT {
            t.plate = Some(Plate { color: c, radius: 0.0, padding: pads.iter().copied().fold(f32::INFINITY, f32::min) * px });
        }
        t.background = Background::Transparent;
    }
    // With a box the margins are inside it.
    let p = if t.plate.is_some() { [0.0; 4] } else { pads };
    t.safe_area = Insets {
        left: text.x + p[0] / w,
        top: text.y + p[1] / h,
        right: 1.0 - text.x - text.w + p[2] / w,
        bottom: 1.0 - text.y - text.h + p[3] / h,
    };
    t.layout = LayoutKind::FullScreen;
    let free = |k: &str| {
        let b = layout.at(k);
        (!b.0.is_null()).then(|| FracRect::new(b.num("x", 0.0) / 100.0, b.num("y", 0.0) / 100.0, b.num("width", 0.0) / 100.0, b.num("height", 0.0) / 100.0))
    };
    let largest = [t.safe_area.left, t.safe_area.top, t.safe_area.right, t.safe_area.bottom].into_iter().fold(0.0, f32::max);
    if layout.text("mode") == Some("free")
        && let (Some(reference), Some(verse)) = (free("referenceBox"), free("verseBox"))
    {
        t.layout = LayoutKind::Free(FreeBoxes { text_box: text, reference, verse, second: None });
        t.safe_area = Insets::uniform(0.0);
    } else if largest > rhema_program::sanitize::MAX_INSET {
        // A band or a corner: too far from an edge to be a margin, so it is placed by hand.
        let edge = t.plate.map_or([pads[0] / w, pads[1] / h, pads[2] / w, pads[3] / h], |p| [p.padding / px / w, p.padding / px / h, p.padding / px / w, p.padding / px / h]);
        let inner = FracRect::new(text.x + edge[0], text.y + edge[1], text.w - edge[0] - edge[2], text.h - edge[1] - edge[3]);
        let line = (old.at("reference").num("fontSize", 40.0) * 1.5 / h).min(inner.h * 0.4);
        let rest = inner.h - line - layout.num("referenceGap", 0.0).max(0.0) / h;
        let below = t.reference_position == RefPosition::Below;
        let reference = FracRect { y: if below { inner.y + inner.h - line } else { inner.y }, h: line, ..inner };
        let verse = FracRect { y: if below { inner.y } else { inner.y + inner.h - rest }, h: rest, ..inner };
        // The old one shrank a long verse as far as it took. This one goes on in parts, which need
        // room for two lines.
        t.primary.size = t.primary.size.min(rest * 1080.0 / (2.0 * t.primary.line_height.max(1.0) * t.min_font_pct));
        t.layout = LayoutKind::Free(FreeBoxes { text_box: text, reference, verse, second: None });
        t.safe_area = Insets::uniform(0.0);
    }
    let t = t.sanitized();
    lost.dedup();
    let note = (!lost.is_empty()).then(|| format!("without {}", lost.join(" and ")));
    match serde_json::to_value(&t) {
        Ok(Value::Object(m)) => Ok((m, note)),
        _ => Err("it can't be written".into()),
    }
}

/// The names here of the themes that came with the previous Rhema, by their old ids.
pub fn builtin(old: &str) -> Option<&'static str> {
    match old {
        "builtin-classic-dark" => Some("Classic Dark"),
        "builtin-modern-light" => Some("Modern Light"),
        "builtin-broadcast-overlay" => Some("Lower Thirds"),
        _ => None,
    }
}

/// A part of the old file. What is missing or of another kind takes a default.
struct Old<'a>(&'a Value);

impl<'a> Old<'a> {
    fn at(&self, k: &str) -> Old<'a> {
        Old(&self.0[k])
    }
    fn num(&self, k: &str, or: f32) -> f32 {
        self.0[k].as_f64().map_or(or, |v| v as f32)
    }
    fn text(&self, k: &str) -> Option<&'a str> {
        self.0[k].as_str()
    }
    fn yes(&self, k: &str) -> bool {
        self.0[k].as_bool() == Some(true)
    }
}

/// A box of `w` × `h` held to a side or corner of `in_`.
fn anchored(anchor: Option<&str>, w: f32, h: f32, in_: FracRect) -> FracRect {
    let a = anchor.unwrap_or("center");
    let along = |start: bool, end: bool, room: f32| if start { 0.0 } else if end { room } else { room / 2.0 };
    FracRect::new(
        in_.x + along(a.ends_with("left"), a.ends_with("right"), in_.w - w),
        in_.y + along(a.starts_with("top"), a.starts_with("bottom"), in_.h - h),
        w,
        h,
    )
}

fn background(b: &Old, images: &Path, lost: &mut Vec<&'static str>) -> Background {
    let base = b.text("color").and_then(color).unwrap_or(Rgba::BLACK);
    match b.text("type") {
        Some("transparent") => Background::Transparent,
        Some("gradient") => {
            let g = b.at("gradient");
            let stops: Vec<(f32, Rgba)> = g.0["stops"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| Some((Old(s).num("position", 0.0) / 100.0, color(Old(s).text("color")?)?)))
                .collect();
            match g.text("type") {
                _ if stops.len() < 2 => Background::Solid { color: base },
                Some("radial") => Background::Radial { stops },
                // Its angles started at the right, not at the top.
                _ => Background::Linear { angle_deg: (g.num("angle", 0.0) + 90.0).rem_euclid(360.0), stops },
            }
        }
        Some("image") => {
            let i = b.at("image");
            let Some(asset) = i.text("url").and_then(|u| picture(u, images)) else {
                lost.push("its background picture");
                return Background::Solid { color: base };
            };
            if i.num("blur", 0.0) > 0.0 {
                lost.push("the blur on its picture");
            }
            let fit = match i.text("fit") {
                Some("contain") => ImageFit::Contain,
                Some("stretch") => ImageFit::Stretch,
                _ => ImageFit::Cover,
            };
            Background::Image { asset, fit, brightness: i.num("brightness", 100.0) / 100.0, tint: i.text("tint").and_then(color), fallback: base }
        }
        _ => Background::Solid { color: base },
    }
}

/// Keeps a picture that is written out in the theme, and returns its name.
fn picture(url: &str, images: &Path) -> Option<String> {
    let (_, data) = url.strip_prefix("data:image/")?.split_once(";base64,")?;
    let a = Asset::new(base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?).ok()?;
    std::fs::create_dir_all(images).ok()?;
    write_atomic(&images.join(&a.id), &a.bytes).ok()?;
    Some(a.id)
}

fn words(v: &Old, sides: &str, px: f32, line: f32, lost: &mut Vec<&'static str>) -> TextSpec {
    let mut t = TextSpec::new(v.num("fontSize", 64.0) * px, v.num("fontWeight", 500.0), v.text("color").and_then(color).unwrap_or(Rgba::WHITE));
    // Its two own fonts are not in this Rhema; these are the closest.
    t.family = match v.text("fontFamily").map(|f| f.trim_end_matches(" Variable").trim()) {
        None | Some("" | "Geist" | "Inter") => None,
        Some(f) if f.starts_with("Source Serif") => Some("Newsreader".into()),
        Some(f) => Some(f.to_owned()),
    };
    t.line_height = v.num("lineHeight", line);
    t.tracking = v.num("letterSpacing", 0.0) * px;
    t.align = match v.text("horizontalAlign").unwrap_or(sides) {
        "left" => TextAlign::Left,
        "right" => TextAlign::Right,
        "justify" => TextAlign::Justify,
        _ => TextAlign::Center,
    };
    t.valign = match v.text("verticalAlign") {
        Some("middle") => VAlign::Center,
        Some("bottom") => VAlign::Bottom,
        _ => VAlign::Top,
    };
    t.uppercase = v.text("textTransform") == Some("uppercase");
    if matches!(v.text("textDecoration"), Some("underline" | "line-through")) {
        lost.push("the line under or through its text");
    }
    let s = v.at("shadow");
    t.shadow = s.text("color").and_then(color).map(|c| TextShadow { dx: s.num("x", 0.0) * px, dy: s.num("y", 0.0) * px, blur: s.num("blur", 0.0) * px, color: c });
    let o = v.at("outline");
    t.outline = o.text("color").and_then(color).map(|c| TextOutline { width: o.num("width", 0.0) * px, color: c });
    t
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(…)` and `rgba(…)`.
fn color(s: &str) -> Option<Rgba> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let long: String = if hex.len() <= 4 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_owned() };
        let n = u32::from_str_radix(&long, 16).ok()?;
        return match long.len() {
            6 => Some(Rgba::rgb(n)),
            8 => Some(Rgba::rgba_hex(n)),
            _ => None,
        };
    }
    let parts = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?.strip_suffix(')')?;
    let n: Vec<f32> = parts.split([',', ' ', '/']).filter(|p| !p.is_empty()).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [r, g, b, ..] = n[..] else { return None };
    Some(Rgba([r as u8, g as u8, b as u8, (n.get(3).unwrap_or(&1.0) * 255.0).round() as u8]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn theme(v: Value) -> (Theme, Option<String>) {
        let dir = tempfile::tempdir().unwrap();
        let (m, note) = convert(v.as_object().unwrap(), dir.path()).unwrap();
        (serde_json::from_value(Value::Object(m)).unwrap(), note)
    }

    fn lower_thirds() -> Value {
        json!({
            "id": "a", "name": "Ours", "resolution": {"width": 1920, "height": 1080},
            "background": {"type": "transparent", "color": "#00f900"},
            "textBox": {"enabled": true, "color": "#000000", "opacity": 0.7, "borderRadius": 12, "padding": 24, "image": null},
            "verseText": {"fontFamily": "Geist Variable", "fontSize": 64, "fontWeight": 500, "color": "#fff", "horizontalAlign": "left",
                "lineHeight": 1.5, "letterSpacing": 0, "shadow": {"color": "rgba(0,0,0,0.8)", "blur": 8, "x": 0, "y": 2}},
            "verseNumbers": {"visible": true, "fontSize": 16, "color": "#fbbf24"},
            "reference": {"fontFamily": "Source Serif 4 Variable", "fontSize": 36, "fontWeight": 600, "color": "#fbbf24", "uppercase": true, "position": "above"},
            "layout": {"anchor": "bottom-center", "offsetX": 0, "offsetY": 0, "padding": {"top": 40, "right": 60, "bottom": 40, "left": 60},
                "textAlign": "left", "backgroundWidth": 100, "backgroundHeight": 100, "textAreaWidth": 100, "textAreaHeight": 32, "referenceGap": 24},
            "transition": {"type": "fade", "duration": 300}
        })
    }

    #[test]
    fn a_band_at_the_bottom_stays_where_it_was() {
        let (t, note) = theme(lower_thirds());
        assert_eq!((t.name.as_str(), t.background, note), ("Ours", Background::Transparent, None));
        let LayoutKind::Free(b) = t.layout else { panic!("{:?}", t.layout) };
        assert!((b.text_box.y - 0.68).abs() < 1e-3 && (b.text_box.h - 0.32).abs() < 1e-3, "{b:?}");
        assert!(b.reference.y > b.text_box.y && b.verse.y > b.reference.y + b.reference.h);
        assert!(b.verse.y + b.verse.h < 1.0);
        assert_eq!(t.plate.unwrap().color, Rgba([0, 0, 0, 179]));
        assert_eq!((t.primary.color, t.primary.align), (Rgba::WHITE, TextAlign::Left));
        assert!((50.0..64.0).contains(&t.primary.size), "two lines fit: {}", t.primary.size);
        assert_eq!(t.primary.shadow.unwrap().color, Rgba([0, 0, 0, 204]));
        assert_eq!((t.reference.family.as_deref(), t.reference.uppercase), (Some("Newsreader"), true));
        assert_eq!(t.verse_numbers.scale, 0.25);
        assert_eq!(t.transition, Transition::Fade { ms: 300 });
    }

    /// `OLD_THEMES=<broadcast-themes.json> OUT=<file>` writes them as new themes, to look at with
    /// `cargo run -p rhema-program --example samples -- <pictures> <file>`.
    #[test]
    #[ignore = "needs a real file of the previous Rhema"]
    fn real_old_themes() {
        let env = |k| std::path::PathBuf::from(std::env::var_os(k).expect(k));
        let v: Value = serde_json::from_slice(&std::fs::read(env("OLD_THEMES")).unwrap()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let made: Vec<_> = v["customThemes"].as_array().unwrap().iter().map(|t| convert(t.as_object().unwrap(), dir.path()).unwrap()).collect();
        made.iter().for_each(|(t, note)| println!("{}: {note:?}", t["name"]));
        std::fs::write(env("OUT"), serde_json::to_vec(&made.into_iter().map(|m| m.0).collect::<Vec<_>>()).unwrap()).unwrap();
    }

    #[test]
    fn a_full_screen_keeps_its_margins_gradient_and_size() {
        let mut v = lower_thirds();
        v["resolution"] = json!({"width": 3840, "height": 2160});
        v["layout"]["textAreaHeight"] = json!(100);
        v["textBox"]["enabled"] = json!(false);
        v["background"] = json!({"type": "gradient", "color": "#000", "gradient":
            {"type": "linear", "angle": 90, "stops": [{"color": "#1a1a3e", "position": 0}, {"color": "#0a0a1a", "position": 100}]}});
        let (t, _) = theme(v);
        assert_eq!(t.layout, LayoutKind::FullScreen);
        assert!((t.safe_area.left - 60.0 / 3840.0).abs() < 1e-4 && (t.safe_area.top - 40.0 / 2160.0).abs() < 1e-4);
        assert_eq!(t.primary.size, 32.0, "lengths are for 1080 lines");
        let Background::Linear { angle_deg, stops } = t.background else { panic!() };
        assert_eq!((angle_deg, stops[1]), (180.0, (1.0, Rgba::rgb(0x0a0a1a))), "from top to bottom");
    }

    #[test]
    fn what_cannot_come_along_is_said_and_half_a_theme_is_refused() {
        let mut v = lower_thirds();
        v["textBox"]["image"] = json!({"url": "data:image/gif;base64,AAAA"});
        v["background"] = json!({"type": "image", "color": "#112233", "image": {"url": "blob:gone"}});
        let (t, note) = theme(v);
        assert_eq!(note.as_deref(), Some("without its background picture and the picture in its text box"));
        assert_eq!(t.background, Background::Solid { color: Rgba::rgb(0x112233) });
        let half = json!({"id": "b", "name": "Half", "background": {"type": "solid"}});
        assert!(convert(half.as_object().unwrap(), Path::new("/nowhere")).is_err());
    }
}
