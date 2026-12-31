//! The words of a Rich Text document, which EasyWorship and ProPresenter keep for every slide.
//! Only text and line breaks are read; fonts, colours, pictures and fields are passed over.

use super::super::text::decode_windows;

/// Groups nested deeper than this are not a slide.
const MAX_DEPTH: usize = 200;

/// Groups whose text is never shown.
const HIDDEN: &[&str] = &[
    "fonttbl",
    "colortbl",
    "expandedcolortbl",
    "stylesheet",
    "listtable",
    "listoverridetable",
    "info",
    "pict",
    "object",
    "header",
    "footer",
    "footnote",
    "fldinst",
    "themedata",
    "generator",
];

#[derive(Clone, Copy)]
struct Group {
    hidden: bool,
    /// How many stand-in characters follow each `\u`.
    stand_ins: usize,
}

struct Reader {
    out: String,
    /// Bytes given as `\'hh` or raw, not decoded yet.
    raw: Vec<u8>,
    /// UTF-16 units given as `\u`, not joined yet.
    units: Vec<u16>,
    code_page: u32,
    /// Stand-in characters still to pass over.
    skip: usize,
}

impl Reader {
    fn flush(&mut self) {
        if !self.raw.is_empty() {
            self.out
                .push_str(&decode_windows(&self.raw, self.code_page));
            self.raw.clear();
        }
        if !self.units.is_empty() {
            self.out.push_str(&String::from_utf16_lossy(&self.units));
            self.units.clear();
        }
    }

    fn byte(&mut self, b: u8) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        if !self.units.is_empty() {
            self.flush();
        }
        self.raw.push(b);
    }

    fn unit(&mut self, u: u16) {
        if !self.raw.is_empty() {
            self.flush();
        }
        self.units.push(u);
    }

    fn text(&mut self, s: &str) {
        self.flush();
        self.out.push_str(s);
    }
}

pub(super) fn is_rtf(bytes: &[u8]) -> bool {
    bytes.trim_ascii_start().starts_with(b"{\\rtf")
}

/// The shown text, with `\n` for every new line. `None` when it is not Rich Text.
pub(super) fn words(rtf: &[u8]) -> Option<String> {
    if !is_rtf(rtf) {
        return None;
    }
    let mut r = Reader {
        out: String::new(),
        raw: Vec::new(),
        units: Vec::new(),
        code_page: 1252,
        skip: 0,
    };
    let mut group = Group {
        hidden: false,
        stand_ins: 1,
    };
    let mut open: Vec<Group> = Vec::new();
    let mut rest = rtf.trim_ascii_start();
    while let Some((&b, after)) = rest.split_first() {
        rest = after;
        match b {
            b'{' => {
                r.skip = 0;
                if open.len() >= MAX_DEPTH {
                    return None;
                }
                open.push(group);
            }
            b'}' => {
                r.skip = 0;
                match open.pop() {
                    Some(g) => group = g,
                    None => break,
                }
                if open.is_empty() {
                    break;
                }
            }
            b'\r' | b'\n' | 0 => {}
            b'\\' => {
                let Some((&c, after)) = rest.split_first() else {
                    break;
                };
                if !c.is_ascii_alphabetic() {
                    rest = after;
                    match c {
                        b'\'' => {
                            let hex = rest.get(..2).and_then(|h| std::str::from_utf8(h).ok());
                            let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) else {
                                continue;
                            };
                            rest = rest.get(2..).unwrap_or_default();
                            if !group.hidden {
                                r.byte(v);
                            }
                        }
                        b'*' => group.hidden = true,
                        _ if group.hidden => {}
                        b'\\' | b'{' | b'}' => r.byte(c),
                        b'~' => r.text(" "),
                        b'_' => r.text("-"),
                        b'\r' | b'\n' => r.text("\n"),
                        _ => {}
                    }
                    continue;
                }
                let letters = rest.iter().take_while(|c| c.is_ascii_alphabetic()).count();
                let (word, after) = rest.split_at(letters);
                let digits = after
                    .iter()
                    .enumerate()
                    .take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && **c == b'-'))
                    .count();
                let (number, after) = after.split_at(digits);
                rest = after.strip_prefix(b" ").unwrap_or(after);
                let word = std::str::from_utf8(word).unwrap_or_default();
                let number: Option<i64> = std::str::from_utf8(number)
                    .ok()
                    .and_then(|n| n.parse().ok());
                if HIDDEN.contains(&word) {
                    group.hidden = true;
                }
                match word {
                    "ansicpg" => {
                        r.flush();
                        r.code_page = number.and_then(|n| u32::try_from(n).ok()).unwrap_or(1252);
                    }
                    "uc" => {
                        group.stand_ins = number.and_then(|n| usize::try_from(n).ok()).unwrap_or(1);
                    }
                    "bin" => {
                        let n = number.and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
                        rest = rest.get(n..).unwrap_or_default();
                    }
                    _ if group.hidden => {}
                    "u" => {
                        // Units over 32767 are written as negative numbers.
                        let unit = number
                            .and_then(|n| u16::try_from(if n < 0 { n + 65_536 } else { n }).ok());
                        if let Some(u) = unit {
                            r.unit(u);
                            r.skip = group.stand_ins;
                        }
                    }
                    "par" | "line" | "sect" | "page" | "row" => r.text("\n"),
                    "tab" | "cell" => r.text(" "),
                    "emdash" => r.text("\u{2014}"),
                    "endash" => r.text("\u{2013}"),
                    "lquote" => r.text("\u{2018}"),
                    "rquote" => r.text("\u{2019}"),
                    "ldblquote" => r.text("\u{201c}"),
                    "rdblquote" => r.text("\u{201d}"),
                    "bullet" => r.text("\u{2022}"),
                    _ => {}
                }
            }
            _ if group.hidden => {}
            b => r.byte(b),
        }
    }
    r.flush();
    Some(r.out)
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn reads_only_the_words() {
        let rtf = br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Arial;}}{\colortbl;\red0\green0\blue0;}{\*\generator X;}\f0\fs48 The river\par
 runs \{home\}\line it\'92s near\par}trailing";
        assert_eq!(
            words(rtf).unwrap(),
            "The river\n runs {home}\nit\u{2019}s near\n"
        );
        // Unicode with stand-ins, a surrogate pair, a negative unit and no stand-in.
        assert_eq!(
            words(br"{\rtf1 \u7884?l\u7885\'3f\u769?run {\uc0\u-10179\u-8704}\uc2\u233\'c3\'a9!}")
                .unwrap(),
            "\u{1ecc}l\u{1ecd}\u{301}run \u{1f600}\u{e9}!".replace('\u{1ecc}', "\u{1ecc}")
        );
        // Cocoa writes a backslash before a real line break.
        assert_eq!(words(b"{\\rtf1 one\\\ntwo}").unwrap(), "one\ntwo");
    }

    #[test]
    fn broken_text_never_panics() {
        assert_eq!(words(b"plain"), None);
        assert_eq!(words("{\\rtf1 ".repeat(5_000).as_bytes()), None);
        let whole = br"{\rtf1\ansi {\*\x y}\u7885?\'e9\bin4 abcd\par end}";
        for n in 0..whole.len() {
            words(&whole[..n]);
        }
        words(b"{\\rtf1\\bin99999999999999999999 x\\'zz\\u99999999 \\uc-4\\u5}");
    }
}
