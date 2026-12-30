//! Colour arithmetic for the picker.

use rhema_program::theme::Rgba;

/// Hue 0–360, saturation and value 0–1. `keep` supplies the parts a grey or black loses.
pub fn to_hsv(c: Rgba, keep: [f32; 3]) -> [f32; 3] {
    let [r, g, b, _] = c.0.map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if max == 0.0 {
        return [keep[0], keep[1], 0.0];
    }
    if d == 0.0 {
        return [keep[0], 0.0, max];
    }
    let hue = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [hue * 60.0, d / max, max]
}

pub fn from_hsv([hue, s, v]: [f32; 3], alpha: u8) -> Rgba {
    let f = |n: f32| {
        let k = (n + hue / 60.0).rem_euclid(6.0);
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    Rgba([f(5.0), f(3.0), f(1.0), alpha])
}

pub fn hex(c: Rgba) -> String {
    let [r, g, b, _] = c.0;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// `#RGB`, `#RRGGBB` or `#RRGGBBAA`, with or without the `#`. Without its own, `alpha` is kept.
pub fn parse(s: &str, alpha: u8) -> Option<Rgba> {
    let s = s.trim().trim_start_matches('#');
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let full = match s.len() {
        3 => s.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => s.to_owned(),
        _ => return None,
    };
    let at = |i: usize| u8::from_str_radix(full.get(i..i + 2)?, 16).ok();
    Some(Rgba([at(0)?, at(2)?, at(4)?, at(6).unwrap_or(alpha)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips() {
        for c in [0xff0000, 0x00ff00, 0x0000ff, 0x101a3a, 0xffd479, 0x808080, 0x000000, 0xffffff, 0x7aa2ff] {
            let c = Rgba::rgb(c);
            assert_eq!(from_hsv(to_hsv(c, [0.0; 3]), 255), c, "{}", hex(c));
        }
        assert_eq!(to_hsv(Rgba::BLACK, [210.0, 0.5, 1.0]), [210.0, 0.5, 0.0], "the hue survives black");
    }

    #[test]
    fn codes_are_read_the_ways_people_type_them() {
        assert_eq!(parse("#7aa2ff", 128), Some(Rgba([0x7a, 0xa2, 0xff, 128])));
        assert_eq!(parse(" fff ", 255), Some(Rgba::WHITE));
        assert_eq!(parse("00000080", 255), Some(Rgba([0, 0, 0, 0x80])));
        assert_eq!(parse("blue", 255), None);
        assert_eq!(parse("éé", 255), None);
    }
}
