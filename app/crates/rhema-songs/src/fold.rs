//! Folding for comparison and search (SONG-51): case, punctuation and diacritics are ignored.
//!
//! Accents and under-dots are dropped by decomposition ("Ọlọ́run" → "olorun", "Ụwa" → "uwa").
//! Letters that do not decompose are mapped by hand: Hausa ɓ ɗ ƙ ƴ, open ɛ ɔ, ŋ, and a few
//! European ones. Apostrophes disappear inside words, a comma between digits disappears, and any
//! other punctuation separates words.

use std::ops::Range;

use unicode_normalization::char::{decompose_canonical, is_combining_mark};

fn special(c: char) -> Option<&'static str> {
    Some(match c {
        'ɓ' => "b",
        'ɗ' | 'đ' | 'ð' => "d",
        'ƙ' => "k",
        'ƴ' => "y",
        'ɛ' | 'ǝ' | 'ə' => "e",
        'ɔ' | 'ø' => "o",
        'ŋ' => "n",
        'ł' => "l",
        'ı' => "i",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        _ => return None,
    })
}

fn is_apostrophe(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2018}'
            | '\u{2019}'
            | '\u{201b}'
            | '\u{2bb}'
            | '\u{2bc}'
            | '`'
            | '\u{b4}'
            | '\u{a78c}'
    )
}

/// Marks and joiners that carry no word of their own.
fn is_silent(c: char) -> bool {
    is_combining_mark(c)
        || matches!(
            c,
            '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}'
        )
}

/// Calls `emit(folded char, byte range of the original char)`; words are separated by one space.
fn walk(s: &str, mut emit: impl FnMut(char, Range<usize>)) {
    let mut gap: Option<Range<usize>> = None;
    let mut started = false;
    let mut last_digit = false;
    let mut it = s.char_indices().peekable();
    while let Some((at, c)) = it.next() {
        let here = at..at + c.len_utf8();
        if is_silent(c) || is_apostrophe(c) {
            continue;
        }
        if c == ',' && last_digit && it.peek().is_some_and(|(_, n)| n.is_ascii_digit()) {
            continue;
        }
        if !c.is_alphanumeric() {
            last_digit = false;
            if started && gap.is_none() {
                gap = Some(here);
            }
            continue;
        }
        if let Some(g) = gap.take() {
            emit(' ', g);
        }
        started = true;
        last_digit = c.is_ascii_digit();
        if c.is_ascii() {
            emit(c.to_ascii_lowercase(), here);
            continue;
        }
        for low in c.to_lowercase() {
            decompose_canonical(low, |d| {
                if is_combining_mark(d) {
                    return;
                }
                match special(d) {
                    Some(r) => r.chars().for_each(|x| emit(x, here.clone())),
                    None => emit(d, here.clone()),
                }
            });
        }
    }
}

/// The folded form used for every comparison.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    walk(s, |c, _| out.push(c));
    out
}

/// The folded form with its spaces removed ("GHS 202" and "ghs202" become equal).
pub fn squash(s: &str) -> String {
    let mut f = fold(s);
    f.retain(|c| c != ' ');
    f
}

/// Folded text that remembers where each byte came from.
pub(crate) struct FoldMap {
    pub text: String,
    origin: Vec<Range<usize>>,
}

impl FoldMap {
    pub fn new(s: &str) -> Self {
        let mut text = String::with_capacity(s.len());
        let mut origin = Vec::with_capacity(s.len());
        walk(s, |c, r| {
            text.push(c);
            origin.extend(std::iter::repeat_n(r, c.len_utf8()));
        });
        Self { text, origin }
    }

    /// The byte range of the original text that produced `folded`, including the combining marks
    /// that follow its last letter.
    pub fn original(&self, folded: Range<usize>, source: &str) -> Option<Range<usize>> {
        let start = self.origin.get(folded.start)?.start;
        let mut end = self.origin.get(folded.end.checked_sub(1)?)?.end;
        while let Some(c) = source.get(end..).and_then(|r| r.chars().next()) {
            if !is_combining_mark(c) {
                break;
            }
            end += c.len_utf8();
        }
        (start < end).then_some(start..end)
    }
}

/// 64-bit FNV-1a: a stable content mark, not a security hash.
pub(crate) fn mark(bytes: &[u8]) -> String {
    let h = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_punctuation_and_diacritics() {
        assert_eq!(fold("Ọlọ́run, Ẹ ṣé!"), "olorun e se");
        // The same word typed with separate combining marks.
        assert_eq!(fold("O\u{323}lo\u{323}\u{301}run"), "olorun");
        assert_eq!(fold("Ɗan Ƙasa Ɓera Ƴanci"), "dan kasa bera yanci");
        assert_eq!(fold("Ụwa ṅụrịa ọṅụ"), "uwa nuria onu");
        assert_eq!(fold("Don’t  stop—now"), "dont stop now");
        assert_eq!(fold("10,000 reasons"), "10000 reasons");
        assert_eq!(fold("one, 2, three"), "one 2 three");
        assert_eq!(fold("  …  "), "");
        assert_eq!(squash("G.H.S. 202"), "ghs202");
    }

    #[test]
    fn maps_back_to_the_original_text() {
        let s = "Ẹ yin O\u{323}lo\u{323}\u{301}run wa";
        let m = FoldMap::new(s);
        let at = m.text.find("olorun").unwrap();
        let r = m.original(at..at + 6, s).unwrap();
        assert_eq!(&s[r], "O\u{323}lo\u{323}\u{301}run");
        let at = m.text.find('e').unwrap();
        assert_eq!(&s[m.original(at..at + 1, s).unwrap()], "Ẹ");
    }
}
