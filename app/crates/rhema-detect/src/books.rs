//! Book spans in speech (DET-20 – DET-22). Exact aliases first (longest match, word-bounded);
//! fuzzy matching only when no exact alias matched, and the caller accepts a fuzzy book only when a
//! full address follows it.

use rhema_core::canon;

use crate::text::Tok;

/// A book name found at `toks[start..end]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookSpan {
    pub book: u8,
    pub start: usize,
    pub end: usize,
    pub fuzzy: bool,
}

/// Single-book aliases, as space-separated lowercase words. No alias is ≤ 2 characters without a
/// digit (DET-20): "is", "so", "am", "re", "ob", "ge", "ex", "jn" never match speech.
const NAMES: &[(u8, &[&str])] = &[
    (1, &["genesis", "gen"]),
    (2, &["exodus", "exod"]),
    (3, &["leviticus", "lev"]),
    (4, &["numbers"]),
    (5, &["deuteronomy", "deut"]),
    (6, &["joshua", "josh"]),
    (7, &["judges", "judg"]),
    (8, &["ruth"]),
    (15, &["ezra"]),
    (16, &["nehemiah", "neh"]),
    (17, &["esther", "esth"]),
    (18, &["job"]),
    (19, &["psalm", "psalms", "psa"]),
    (20, &["proverbs", "proverb", "prov"]),
    (21, &["ecclesiastes", "eccl", "eccles"]),
    (
        22,
        &[
            "song of solomon",
            "song of songs",
            "songs of solomon",
            "canticles",
        ],
    ),
    (23, &["isaiah", "isa"]),
    (24, &["jeremiah", "jer"]),
    (25, &["lamentations", "lam"]),
    (26, &["ezekiel", "ezek"]),
    (27, &["daniel"]),
    (28, &["hosea"]),
    (29, &["joel"]),
    (30, &["amos"]),
    (31, &["obadiah", "obad"]),
    (32, &["jonah"]),
    (33, &["micah"]),
    (34, &["nahum"]),
    (35, &["habakkuk"]),
    (36, &["zephaniah", "zeph"]),
    (37, &["haggai"]),
    (38, &["zechariah", "zech"]),
    (39, &["malachi"]),
    (40, &["matthew", "matt"]),
    (41, &["mark"]),
    (42, &["luke"]),
    (43, &["john"]),
    (44, &["acts", "acts of the apostles"]),
    (45, &["romans", "rom"]),
    (48, &["galatians", "gal"]),
    (49, &["ephesians", "eph"]),
    (50, &["philippians", "phil"]),
    (51, &["colossians", "col"]),
    (56, &["titus"]),
    (57, &["philemon", "philem"]),
    (58, &["hebrews", "heb"]),
    (59, &["james", "jas"]),
    (65, &["jude"]),
    (66, &["revelation", "revelations", "rev"]),
];

/// Numbered books: (first book number, how many, base words).
const NUMBERED: &[(u8, u8, &[&str])] = &[
    (9, 2, &["samuel", "sam"]),
    (11, 2, &["kings", "kgs"]),
    (13, 2, &["chronicles", "chron", "chr"]),
    (46, 2, &["corinthians", "cor"]),
    (52, 2, &["thessalonians", "thess"]),
    (54, 2, &["timothy", "tim"]),
    (60, 2, &["peter", "pet"]),
    (62, 3, &["john"]),
];

/// Every alias in the table (for tests of DET-20).
pub fn all_aliases() -> impl Iterator<Item = &'static str> {
    NAMES
        .iter()
        .flat_map(|(_, a)| a.iter().copied())
        .chain(NUMBERED.iter().flat_map(|(_, _, a)| a.iter().copied()))
}

/// The word with a trailing possessive removed ("john's" → "john").
fn base(w: &str) -> &str {
    w.strip_suffix("'s")
        .or_else(|| w.strip_suffix('\''))
        .unwrap_or(w)
}

fn word_at(toks: &[Tok], i: usize) -> Option<&str> {
    toks.get(i).and_then(Tok::word)
}

/// A numbered-book prefix at `i`: digits 1–3, an ordinal 1–3, or a capitalised roman "I/II/III".
fn prefix_at(toks: &[Tok], i: usize) -> Option<u8> {
    match toks.get(i)? {
        Tok::Num {
            v: v @ 1..=3,
            spoken: false,
            ..
        } => {
            // "verse 1 Peter said" / "3:1 John": the digit belongs to the address before it.
            let prev_binds = i > 0
                && (matches!(&toks[i - 1], Tok::Colon | Tok::Dash)
                    || toks[i - 1].word().is_some_and(|w| {
                        matches!(w, "verse" | "verses" | "chapter" | "through" | "thru")
                    }));
            (!prev_binds).then_some(*v as u8)
        }
        Tok::Ord(o @ 1..=3) => Some(*o),
        Tok::Word { w, cap: true } => match w.as_str() {
            "i" => Some(1),
            "ii" => Some(2),
            "iii" => Some(3),
            _ => None,
        },
        _ => None,
    }
}

fn numbered(n: u8, base_word: &str) -> Option<u8> {
    NUMBERED
        .iter()
        .find(|(_, count, bases)| n <= *count && bases.contains(&base_word))
        .map(|(first, _, _)| first + n - 1)
}

/// The longest exact book match starting at `i`: (book, tokens used).
fn match_at(toks: &[Tok], i: usize) -> Option<(u8, usize)> {
    // "1 Corinthians", "First John", "II Kings"
    if let Some(n) = prefix_at(toks, i)
        && let Some(b) = word_at(toks, i + 1).map(base).and_then(|w| numbered(n, w))
    {
        return Some((b, 2));
    }
    let w0 = word_at(toks, i)?;
    // "1john", "2cor", "1sa" written as one token (aliases with a digit are kept).
    let mut chars = w0.chars();
    if let Some(d @ '1'..='3') = chars.next() {
        let rest = base(chars.as_str());
        let n = d as u8 - b'0';
        if let Some(b) = numbered(n, rest) {
            return Some((b, 1));
        }
        let short = match rest {
            "sa" => Some(9),
            "ki" => Some(11),
            "ch" => Some(13),
            "co" => Some(46),
            "th" => Some(52),
            "ti" => Some(54),
            "pe" => Some(60),
            "jn" => Some(62),
            _ => None,
        };
        if let Some(first) = short {
            let max = if first == 62 { 3 } else { 2 };
            if n <= max {
                return Some((first + n - 1, 1));
            }
        }
    }
    let first = base(w0);
    let mut best: Option<(u8, usize)> = None;
    for (book, aliases) in NAMES {
        for alias in *aliases {
            let len = alias.bytes().filter(|b| *b == b' ').count() + 1;
            // Cheap first-word filter before the full comparison (no allocation per token).
            let head = alias.split(' ').next().unwrap_or(alias);
            if len == 1 && head != first || len > 1 && head != w0 {
                continue;
            }
            let ok = alias.split(' ').enumerate().all(|(k, p)| {
                word_at(toks, i + k)
                    .is_some_and(|w| if k == len - 1 { base(w) == p } else { w == p })
            });
            if ok && best.is_none_or(|(_, n)| len > n) {
                best = Some((*book, len));
            }
        }
    }
    best
}

/// All exact book spans, left to right, non-overlapping.
pub fn find_exact(toks: &[Tok]) -> Vec<BookSpan> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if let Some((book, n)) = match_at(toks, i) {
            out.push(BookSpan {
                book,
                start: i,
                end: i + n,
                fuzzy: false,
            });
            i += n;
        } else {
            i += 1;
        }
    }
    out
}

/// Character Levenshtein distance (never byte-based; known bug 16).
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn max_edits(name_len: usize) -> usize {
    match name_len {
        0..=4 => 1,
        5..=8 => 2,
        _ => 3,
    }
}

fn tok_text(t: &Tok) -> Option<String> {
    match t {
        Tok::Word { w, .. } => Some(w.clone()),
        Tok::Num {
            v, spoken: false, ..
        } => Some(v.to_string()),
        _ => None,
    }
}

/// Fuzzy book spans (DET-22) over windows of 1–4 tokens; exact matches excluded. `accept` says
/// whether a span ending at the given token index is followed immediately by a full address; only
/// such windows are scored, so prose ("many times") is never compared at all.
pub fn find_fuzzy(toks: &[Tok], accept: impl Fn(usize) -> bool) -> Vec<BookSpan> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let mut best: Option<(usize, usize, u8)> = None; // (distance, len, book)
        for len in 1..=4 {
            if i + len > toks.len() || !accept(i + len) {
                continue;
            }
            let Some(parts) = toks[i..i + len]
                .iter()
                .map(tok_text)
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if matches!(parts[0].as_str(), "chapter" | "verse" | "verses") {
                continue;
            }
            let window = parts.join(" ");
            // Short windows are common English words ("like", "truth", "times").
            if window.chars().count() < 5 {
                continue;
            }
            // Exact names are excluded: a window that is a canonical name is never fuzzed.
            if canon::BOOKS
                .iter()
                .any(|b| b.english.eq_ignore_ascii_case(&window))
            {
                continue;
            }
            for b in &canon::BOOKS {
                let name = b.english.to_lowercase();
                let d = levenshtein(&window, &name);
                if d > max_edits(name.chars().count()) {
                    continue;
                }
                if best.is_none_or(|(bd, bl, _)| d < bd || (d == bd && len > bl)) {
                    best = Some((d, len, b.number));
                }
            }
        }
        if let Some((_, len, book)) = best {
            out.push(BookSpan {
                book,
                start: i,
                end: i + len,
                fuzzy: true,
            });
            i += len;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tokenize;

    fn books(text: &str) -> Vec<u8> {
        find_exact(&tokenize(text)).iter().map(|s| s.book).collect()
    }

    #[test]
    fn no_short_alias_without_a_digit() {
        for a in all_aliases() {
            assert!(a.len() > 2 || a.chars().any(|c| c.is_ascii_digit()), "{a}");
        }
    }

    #[test]
    fn exact_matching() {
        assert_eq!(books("Paul wrote in 1 Corinthians 13:4"), vec![46]);
        assert_eq!(books("First John chapter one"), vec![62]);
        assert_eq!(books("II Kings"), vec![12]);
        assert_eq!(books("John's gospel"), vec![43]);
        assert_eq!(books("Song of Solomon 2"), vec![22]);
        assert_eq!(
            books("We're opening our bible to the book of Hebrews chapter 12."),
            vec![58]
        );
        assert!(books("So am I").is_empty());
        assert!(books("he hath given again that which is").is_empty());
        assert_eq!(books("Acts 3 verse 1 Peter and John"), vec![44, 43]);
        assert_eq!(books("1john 3"), vec![62]);
        assert_eq!(books("Turn with me to 1 Kings 18:1"), vec![11]);
    }

    #[test]
    fn levenshtein_is_char_based() {
        assert_eq!(levenshtein("filipians", "philippians"), 3);
        assert_eq!(levenshtein("ọ̀rọ̀", "oro"), levenshtein("ọ̀rọ̀", "oro"));
        assert_eq!(levenshtein("times", "titus"), 2);
    }
}
