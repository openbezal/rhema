//! Suggested-filename sanitiser (06-data §4.9).

/// Byte limit for the whole name, extension included.
pub const MAX_NAME_BYTES: usize = 180;
const FALLBACK: &str = "rhema-export";

/// `title` + `.ext`, safe on Windows, macOS and Linux.
///
/// Control chars and `<>:"/\|?*` become `_`; trailing dots and spaces are trimmed; the name is cut
/// to 180 bytes at a char boundary; Windows device names (CON, PRN, AUX, NUL, COM1–9, LPT1–9, also
/// with ¹²³, any case) get a `_` prefix, checked after truncation and before the extension; an empty
/// result becomes `rhema-export`; an extension already on `title` is not doubled.
pub fn sanitize_filename(title: &str, ext: &str) -> String {
    let ext = ext.trim_start_matches('.');
    let dotted = format!(".{ext}");
    let mut stem: &str = title.trim();
    if !ext.is_empty()
        && stem.len() > dotted.len()
        && stem.to_lowercase().ends_with(&dotted.to_lowercase())
    {
        stem = stem.get(..stem.len() - dotted.len()).unwrap_or(stem);
    }
    let mut s: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let budget = MAX_NAME_BYTES.saturating_sub(if ext.is_empty() { 0 } else { dotted.len() });
    s = finish(s, budget);
    if is_reserved(&s) {
        s = finish(format!("_{s}"), budget);
    }
    if ext.is_empty() {
        s
    } else {
        format!("{s}{dotted}")
    }
}

fn finish(mut s: String, budget: usize) -> String {
    truncate_at_char(&mut s, budget);
    let trimmed = s.trim_end_matches(['.', ' ']).to_owned();
    if trimmed.is_empty() {
        FALLBACK.to_owned()
    } else {
        trimmed
    }
}

fn truncate_at_char(s: &mut String, max: usize) {
    if s.len() <= max {
        return;
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
}

/// Windows treats `CON`, `con.txt` and `COM¹ .tar` alike: the part before the first dot, with
/// trailing spaces ignored. Per §4.9 a superscript digit also counts on CON/PRN/AUX/NUL.
fn is_reserved(stem: &str) -> bool {
    let base = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_lowercase();
    let plain = base.trim_end_matches(['¹', '²', '³']);
    let one_sup = base.chars().count() - plain.chars().count() <= 1;
    if one_sup && matches!(plain, "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let (head, tail) = base.split_at(base.char_indices().nth(3).map_or(base.len(), |(i, _)| i));
    (head == "com" || head == "lpt")
        && matches!(
            tail,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_a22() {
        assert_eq!(sanitize_filename("CON.json", "json"), "_CON.json");
        assert_eq!(sanitize_filename("aux¹", "json"), "_aux¹.json");
        let long = "é".repeat(150); // 300 bytes
        let out = sanitize_filename(&long, "json");
        assert!(out.len() <= MAX_NAME_BYTES, "{}", out.len());
        assert!(out.ends_with(".json"));
    }

    #[test]
    fn rules() {
        assert_eq!(
            sanitize_filename("Sunday: 9/12 <AM>?", "json"),
            "Sunday_ 9_12 _AM__.json"
        );
        assert_eq!(sanitize_filename("tab\there\u{7}", "txt"), "tab_here_.txt");
        assert_eq!(sanitize_filename("name. . ", "json"), "name.json");
        assert_eq!(sanitize_filename("", "json"), "rhema-export.json");
        assert_eq!(sanitize_filename("...", "json"), "rhema-export.json");
        assert_eq!(sanitize_filename("notes.JSON", "json"), "notes.json");
        assert_eq!(sanitize_filename("lpt9", "txt"), "_lpt9.txt");
        assert_eq!(sanitize_filename("Com3.tar", "gz"), "_Com3.tar.gz");
        assert_eq!(sanitize_filename("nul ", "json"), "_nul.json");
        assert_eq!(sanitize_filename("console", "json"), "console.json");
        assert_eq!(sanitize_filename("com10", "json"), "com10.json");
        assert_eq!(sanitize_filename("com0", "json"), "com0.json");
    }

    #[test]
    fn reserved_check_runs_after_truncation() {
        // Truncation exposes trailing dots/spaces which are trimmed; the reserved check sees the final stem.
        let title = format!("CON{}", " ".repeat(300));
        assert_eq!(sanitize_filename(&title, "json"), "_CON.json");
        let title = format!("x{}", "y".repeat(400));
        let out = sanitize_filename(&title, "json");
        assert_eq!(out.len(), MAX_NAME_BYTES);
    }
}
