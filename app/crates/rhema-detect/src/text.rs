//! Normalisation and tokenising (DET-10 – DET-14). Everything here is char-aware: the original
//! string is never byte-sliced at an offset computed on another string (known bug 16).

/// One token of a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    /// A lowercased word. Apostrophes are word-internal ("we're", "john's"). `cap`: the original
    /// began with an uppercase letter.
    Word {
        w: String,
        cap: bool,
    },
    /// A number, from digits or number words.
    Num {
        v: u32,
        /// Came from number words ("thirty two").
        spoken: bool,
        /// Could still grow on the next partial (DET-111): a lone tens word, "N hundred", or the
        /// digits 10, 20, …, 90 or a multiple of 100.
        ext: bool,
        /// A single digit written as a digit (digit-run joining, DET-11).
        single: bool,
    },
    /// An ordinal: "first"–"tenth", "1st"–"10th".
    Ord(u8),
    Colon,
    Dash,
    Comma,
    /// Sentence end: `.` `!` `?` `;`.
    Stop,
}

impl Tok {
    pub fn word(&self) -> Option<&str> {
        match self {
            Tok::Word { w, .. } => Some(w),
            _ => None,
        }
    }
    pub fn is_word(&self, s: &str) -> bool {
        self.word() == Some(s)
    }
    pub fn num(&self) -> Option<u32> {
        match self {
            Tok::Num { v, .. } => Some(*v),
            _ => None,
        }
    }
    pub fn is_num(&self) -> bool {
        matches!(self, Tok::Num { .. })
    }
    pub fn ext(&self) -> bool {
        matches!(self, Tok::Num { ext: true, .. })
    }
}

#[derive(Debug)]
enum Raw {
    Word(String),
    Digits(String),
    Colon,
    Dash { tight: bool },
    Comma,
    Stop,
}

fn is_apostrophe(c: char) -> bool {
    c == '\'' || c == '’' || c == '‘'
}

fn lex(text: &str) -> Vec<Raw> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_alphanumeric() {
            let mut s = String::new();
            while i < chars.len() {
                let c = chars[i];
                if c.is_alphanumeric() {
                    s.push(c);
                    i += 1;
                } else if is_apostrophe(c) && i + 1 < chars.len() && chars[i + 1].is_alphanumeric()
                {
                    s.push('\'');
                    i += 1;
                } else {
                    break;
                }
            }
            if s.bytes().all(|b| b.is_ascii_digit()) {
                out.push(Raw::Digits(s));
            } else {
                out.push(Raw::Word(s));
            }
            continue;
        }
        match c {
            ':' => out.push(Raw::Colon),
            '-' | '–' | '—' => {
                let before = i > 0 && !chars[i - 1].is_whitespace();
                let after = i + 1 < chars.len() && !chars[i + 1].is_whitespace();
                out.push(Raw::Dash {
                    tight: before && after,
                });
            }
            ',' => out.push(Raw::Comma),
            '.' | '!' | '?' | ';' => out.push(Raw::Stop),
            _ => {}
        }
        i += 1;
    }
    out
}

pub(crate) fn unit_word(w: &str) -> Option<u32> {
    Some(match w {
        "zero" => 0,
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        "eleven" => 11,
        "twelve" => 12,
        "thirteen" => 13,
        "fourteen" => 14,
        "fifteen" => 15,
        "sixteen" => 16,
        "seventeen" => 17,
        "eighteen" => 18,
        "nineteen" => 19,
        _ => return None,
    })
}

pub(crate) fn tens_word(w: &str) -> Option<u32> {
    Some(match w {
        "twenty" => 20,
        "thirty" => 30,
        "forty" | "fourty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ => return None,
    })
}

fn ordinal_word(w: &str) -> Option<u8> {
    Some(match w {
        "first" | "1st" => 1,
        "second" | "2nd" => 2,
        "third" | "3rd" => 3,
        "fourth" | "4th" => 4,
        "fifth" | "5th" => 5,
        "sixth" | "6th" => 6,
        "seventh" | "7th" => 7,
        "eighth" | "8th" => 8,
        "ninth" | "9th" => 9,
        "tenth" | "10th" => 10,
        _ => return None,
    })
}

fn digits_ext(v: u32) -> bool {
    (10..=90).contains(&v) && v.is_multiple_of(10) || v >= 100 && v.is_multiple_of(100)
}

/// Intermediate token list before number words are folded.
#[derive(Debug)]
enum Pre {
    Word { w: String, cap: bool },
    Tok(Tok),
    TightDash,
}

/// Tokenise a transcript: lex, fold number words, join digit runs, strip fillers.
pub fn tokenize(text: &str) -> Vec<Tok> {
    let pre: Vec<Pre> = lex(text)
        .into_iter()
        .map(|r| match r {
            Raw::Word(s) => {
                let cap = s.chars().next().is_some_and(char::is_uppercase);
                let w = s.to_lowercase();
                match ordinal_word(&w) {
                    Some(o) => Pre::Tok(Tok::Ord(o)),
                    None => Pre::Word { w, cap },
                }
            }
            Raw::Digits(s) => {
                let v: u32 = if s.len() > 6 {
                    u32::MAX
                } else {
                    s.parse().unwrap_or(u32::MAX)
                };
                Pre::Tok(Tok::Num {
                    v,
                    spoken: false,
                    ext: digits_ext(v),
                    single: s.len() == 1,
                })
            }
            Raw::Colon => Pre::Tok(Tok::Colon),
            Raw::Dash { tight: true } => Pre::TightDash,
            Raw::Dash { tight: false } => Pre::Tok(Tok::Dash),
            Raw::Comma => Pre::Tok(Tok::Comma),
            Raw::Stop => Pre::Tok(Tok::Stop),
        })
        .collect();
    let toks = fold_numbers(&pre);
    let toks = join_digit_runs(toks);
    strip_fillers(toks)
}

fn pre_word(p: Option<&Pre>) -> Option<&str> {
    match p {
        Some(Pre::Word { w, .. }) => Some(w),
        _ => None,
    }
}

/// A spoken number 0–99 starting at `i`: (value, tokens used, ext).
fn spoken_below_100(pre: &[Pre], i: usize) -> Option<(u32, usize, bool)> {
    let w = pre_word(pre.get(i))?;
    if let Some(t) = tens_word(w) {
        // "twenty-two" (tight hyphen) or "twenty two".
        if matches!(pre.get(i + 1), Some(Pre::TightDash))
            && let Some(u) = pre_word(pre.get(i + 2))
                .and_then(unit_word)
                .filter(|u| (1..=9).contains(u))
        {
            return Some((t + u, 3, false));
        }
        if let Some(u) = pre_word(pre.get(i + 1))
            .and_then(unit_word)
            .filter(|u| (1..=9).contains(u))
        {
            return Some((t + u, 2, false));
        }
        return Some((t, 1, true));
    }
    unit_word(w).map(|u| (u, 1, false))
}

fn fold_numbers(pre: &[Pre]) -> Vec<Tok> {
    let mut out = Vec::with_capacity(pre.len());
    let mut i = 0;
    while i < pre.len() {
        // "a hundred [and M]"
        if pre_word(pre.get(i)) == Some("a") && pre_word(pre.get(i + 1)) == Some("hundred") {
            let (v, used, ext) = hundred_tail(pre, i + 2, 100);
            out.push(Tok::Num {
                v,
                spoken: true,
                ext,
                single: false,
            });
            i += 2 + used;
            continue;
        }
        if pre_word(pre.get(i)) == Some("hundred") {
            let (v, used, ext) = hundred_tail(pre, i + 1, 100);
            out.push(Tok::Num {
                v,
                spoken: true,
                ext,
                single: false,
            });
            i += 1 + used;
            continue;
        }
        if let Some((v, used, ext)) = spoken_below_100(pre, i) {
            // "one-oh-five" = 105.
            if used == 1
                && (1..=9).contains(&v)
                && matches!(pre.get(i + 1), Some(Pre::TightDash))
                && matches!(pre_word(pre.get(i + 2)), Some("oh" | "o" | "zero"))
                && matches!(pre.get(i + 3), Some(Pre::TightDash))
                && let Some(u) = pre_word(pre.get(i + 4))
                    .and_then(unit_word)
                    .filter(|u| (0..=9).contains(u))
            {
                out.push(Tok::Num {
                    v: v * 100 + u,
                    spoken: true,
                    ext: false,
                    single: false,
                });
                i += 5;
                continue;
            }
            // "one oh five" without hyphens, as speech-to-text writes it.
            if used == 1
                && (1..=9).contains(&v)
                && pre_word(pre.get(i + 1)) == Some("oh")
                && let Some(u) = pre_word(pre.get(i + 2))
                    .and_then(unit_word)
                    .filter(|u| (1..=9).contains(u))
            {
                out.push(Tok::Num {
                    v: v * 100 + u,
                    spoken: true,
                    ext: false,
                    single: false,
                });
                i += 3;
                continue;
            }
            // "N hundred [and] M"
            if used == 1 && (1..=9).contains(&v) && pre_word(pre.get(i + 1)) == Some("hundred") {
                let (total, used2, ext2) = hundred_tail(pre, i + 2, v * 100);
                out.push(Tok::Num {
                    v: total,
                    spoken: true,
                    ext: ext2,
                    single: false,
                });
                i += 2 + used2;
                continue;
            }
            out.push(Tok::Num {
                v,
                spoken: true,
                ext,
                single: false,
            });
            i += used;
            continue;
        }
        match &pre[i] {
            Pre::Word { w, cap } => out.push(Tok::Word {
                w: w.clone(),
                cap: *cap,
            }),
            Pre::Tok(t) => out.push(t.clone()),
            // A hyphen between digits or other words: a range dash.
            Pre::TightDash => out.push(Tok::Dash),
        }
        i += 1;
    }
    out
}

/// After "hundred": optional "and", then a number 1–99. Returns (total, tokens used, ext).
fn hundred_tail(pre: &[Pre], i: usize, base: u32) -> (u32, usize, bool) {
    let skip_and = usize::from(pre_word(pre.get(i)) == Some("and"));
    if let Some((v, used, ext)) = spoken_below_100(pre, i + skip_and).filter(|(v, _, _)| *v >= 1) {
        return (base + v, skip_and + used, ext);
    }
    if let Some(Pre::Tok(Tok::Num {
        v, spoken: false, ..
    })) = pre.get(i + skip_and)
        && (1..=99).contains(v)
    {
        return (base + v, skip_and + 1, false);
    }
    (base, 0, true)
}

/// DET-11: runs of 3+ adjacent single digits join into one number; two never join.
fn join_digit_runs(toks: Vec<Tok>) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        let run = toks[i..]
            .iter()
            .take_while(|t| {
                matches!(
                    t,
                    Tok::Num {
                        single: true,
                        spoken: false,
                        ..
                    }
                )
            })
            .count();
        if run >= 3 {
            let s: String = toks[i..i + run]
                .iter()
                .filter_map(Tok::num)
                .map(|d| char::from(b'0' + d as u8))
                .collect();
            let v = s.parse().unwrap_or(u32::MAX);
            out.push(Tok::Num {
                v,
                spoken: false,
                ext: false,
                single: false,
            });
            i += run;
        } else {
            out.push(toks[i].clone());
            i += 1;
        }
    }
    out
}

const FILLERS: &[&[&str]] = &[
    &["please", "open", "your", "bibles", "to"],
    &["please", "open", "your", "bible", "to"],
    &["open", "your", "bibles", "to"],
    &["open", "your", "bible", "to"],
    &["let", "us", "turn", "to"],
    &["let's", "turn", "to"],
    &["turn", "in", "your", "bibles", "to"],
    &["turn", "in", "your", "bible", "to"],
    &["go", "to", "the", "book", "of"],
    &["the", "book", "of"],
    &["book", "of"],
    &["if", "you'll", "turn", "to"],
    &["if", "you", "turn", "to"],
    &["we", "will", "be", "reading", "from"],
    &["we", "read", "in"],
    &["the", "bible", "says", "in"],
    &["it", "says", "in"],
    &["as", "we", "see", "in"],
    &["as", "written", "in"],
    &["let's", "go", "to"],
    &["let", "us", "go", "to"],
];

/// DET-10: remove filler phrases; "look at" only before a capitalised word.
fn strip_fillers(toks: Vec<Tok>) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    'outer: while i < toks.len() {
        for f in FILLERS {
            if f.iter()
                .enumerate()
                .all(|(k, w)| toks.get(i + k).is_some_and(|t| t.is_word(w)))
            {
                i += f.len();
                continue 'outer;
            }
        }
        if toks[i].is_word("look")
            && toks.get(i + 1).is_some_and(|t| t.is_word("at"))
            && matches!(toks.get(i + 2), Some(Tok::Word { cap: true, .. }))
        {
            i += 2;
            continue;
        }
        out.push(toks[i].clone());
        i += 1;
    }
    out
}

/// Lowercased words of `text` (letters, digits, word-internal apostrophes), for text matching
/// (reading mode, paraphrase reasons).
pub fn words(text: &str) -> Vec<String> {
    lex(text)
        .into_iter()
        .filter_map(|r| match r {
            Raw::Word(s) | Raw::Digits(s) => Some(s.to_lowercase()),
            _ => None,
        })
        .collect()
}

/// The last `max` bytes of `s`, cut at a char boundary (DET-82).
pub fn tail_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nums(text: &str) -> Vec<u32> {
        tokenize(text).iter().filter_map(Tok::num).collect()
    }

    #[test]
    fn number_words() {
        assert_eq!(nums("thirty two verse one"), vec![32, 1]);
        assert_eq!(nums("twenty-two"), vec![22]);
        assert_eq!(nums("one-oh-five"), vec![105]);
        assert_eq!(nums("a hundred and nineteen"), vec![119]);
        assert_eq!(nums("one hundred five"), vec![105]);
        assert_eq!(nums("one nineteen"), vec![1, 19]);
        assert_eq!(nums("fifty three"), vec![53]);
        assert_eq!(nums("hundred"), vec![100]);
    }

    #[test]
    fn ranges_are_not_compounds() {
        let t = tokenize("28-30");
        assert_eq!(t.len(), 3);
        assert_eq!(t[1], Tok::Dash);
        let t = tokenize("twenty-eight to thirty");
        assert_eq!(nums("twenty-eight to thirty"), vec![28, 30]);
        assert!(t[0].num() == Some(28) && !t[0].ext());
        assert!(tokenize("thirty")[0].ext());
    }

    #[test]
    fn digit_runs() {
        assert_eq!(nums("Psalm 1 1 2 verse one"), vec![112, 1]);
        assert_eq!(nums("Galatians 5 1"), vec![5, 1]);
        assert_eq!(nums("Psalm 1, 1 2"), vec![1, 1, 2]);
    }

    #[test]
    fn apostrophes_are_word_internal() {
        let t = tokenize("We're opening John's gospel");
        assert_eq!(t[0].word(), Some("we're"));
        assert_eq!(t[2].word(), Some("john's"));
    }

    #[test]
    fn fillers_are_stripped() {
        let t = tokenize("Please open your bibles to Ephesians");
        assert_eq!(t.len(), 1);
        let t = tokenize("now look at Genesis");
        assert_eq!(t.len(), 2);
        let t = tokenize("now look at this");
        assert_eq!(t.len(), 4);
    }

    #[test]
    fn tail_is_char_safe() {
        let s = "Àwọn ọ̀rọ̀ ".repeat(50);
        let t = tail_bytes(&s, 101);
        assert!(t.len() <= 101);
    }
}
