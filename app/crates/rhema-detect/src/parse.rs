//! The address grammar (DET-23 – DET-32): turns a token list into an ordered list of mentions —
//! book-bound addresses, book-less addresses, bare numbers and correction markers. No context is
//! consulted here except existence checks for the split-chapter and "one nineteen" rules.

use crate::books::{self, BookSpan};
use crate::text::Tok;

/// Existence checks against the primary translation (DET-50).
pub trait Exists {
    fn chapter(&self, book: u8, chapter: u16) -> bool;
    fn verse(&self, book: u8, chapter: u16, verse: u16) -> bool;
}

/// Which grammar form produced an address (drives confidence, DET-71).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// `C:V`
    Colon,
    /// "chapter C [… verse V]"
    ChapterKw,
    /// "C … verse V"
    NumVerse,
    /// "C V" / "C and V"
    Pair,
    /// A chapter with no verse.
    ChapterOnly,
    /// "verse V" with no chapter.
    VerseOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Addr {
    pub form: Form,
    pub chapter: Option<u16>,
    pub verse: Option<u16>,
    pub end: Option<u16>,
    /// The "chapter" keyword was spoken.
    pub chapter_kw: bool,
    /// Not to be shown on a partial: the last number is the utterance's last token and could
    /// still grow (DET-111), or this is a bare number pair (DET-31).
    pub held: bool,
    /// Index after the last consumed token.
    pub next: usize,
}

impl Addr {
    pub fn is_full(&self) -> bool {
        self.chapter.is_some() && self.verse.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionKind {
    /// A book name, with the address bound to it (None: the name alone).
    Book {
        book: u8,
        fuzzy: bool,
        addr: Option<Addr>,
    },
    /// An address with no book: "chapter C [verse V]", "verse V", "C:V", "C verse V", "C V".
    Bookless(Addr),
    /// A lone number opening the utterance ("3", "22. Acts three"). `held` is always true: it
    /// fires on the final only.
    BareNum { n: u16, held: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Mention {
        pos: usize,
        kind: MentionKind,
    },
    /// "sorry", "rather", "I mean/meant", "no," before a book/chapter/number (DET-30).
    Correct {
        pos: usize,
    },
}

impl Item {
    fn pos(&self) -> usize {
        match self {
            Item::Mention { pos, .. } | Item::Correct { pos } => *pos,
        }
    }
}

/// The parsed utterance.
#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub items: Vec<Item>,
    pub books: Vec<BookSpan>,
}

fn is_word(toks: &[Tok], i: usize, w: &str) -> bool {
    toks.get(i).is_some_and(|t| t.is_word(w))
}

fn is_verse_kw(toks: &[Tok], i: usize) -> bool {
    toks.get(i)
        .and_then(Tok::word)
        .is_some_and(|w| w == "verse" || w == "verses")
}

/// The word that ties an address to what it is part of ("chapter 3 of", "verse 5 in").
fn is_of(toks: &[Tok], i: usize) -> bool {
    is_word(toks, i, "of") || is_word(toks, i, "in")
}

fn skip_commas(toks: &[Tok], mut i: usize, end: usize) -> usize {
    while i < end && toks[i] == Tok::Comma {
        i += 1;
    }
    i
}

/// After a verse keyword: skip Deepgram stutters ("verse verse 5") and commas.
fn skip_verse_kws(toks: &[Tok], mut i: usize, end: usize) -> usize {
    loop {
        i = skip_commas(toks, i, end);
        if i < end && is_verse_kw(toks, i) {
            i += 1;
        } else {
            return i;
        }
    }
}

fn num_at(toks: &[Tok], i: usize, end: usize) -> Option<u16> {
    if i >= end {
        return None;
    }
    toks[i]
        .num()
        .filter(|v| (1..=999).contains(v))
        .map(|v| v as u16)
}

/// DET-14: "-", "to", "through", "thru", optional "verse(s)", then the end number.
fn range_at(toks: &[Tok], i: usize, end: usize, start: u16) -> Option<(u16, usize)> {
    if i >= end {
        return None;
    }
    let is_range = toks[i] == Tok::Dash
        || toks[i]
            .word()
            .is_some_and(|w| matches!(w, "to" | "through" | "thru"));
    if !is_range {
        return None;
    }
    let j = skip_verse_kws(toks, i + 1, end);
    let e = num_at(toks, j, end)?;
    (e > start).then_some((e, j + 1))
}

/// DET-32: a colon pair preceded by "at" or followed by am/pm/o'clock is a time of day.
fn is_time(toks: &[Tok], c_idx: usize, after: usize) -> bool {
    if c_idx > 0 && toks[c_idx - 1].is_word("at") {
        return true;
    }
    let w = |k: usize| toks.get(after + k).and_then(Tok::word);
    matches!(w(0), Some("am" | "pm" | "a.m" | "p.m" | "o'clock"))
        || matches!(
            (w(0), w(1)),
            (Some("a" | "p"), Some("m")) | (Some("o"), Some("clock"))
        )
}

fn concat(a: u16, b: u16) -> Option<u16> {
    // Widened: "Acts 999 99" must not overflow u16.
    let (a, b) = (u32::from(a), u32::from(b));
    let v = match b {
        1..=9 => a * 10 + b,
        10..=99 => a * 100 + b,
        _ => return None,
    };
    u16::try_from(v).ok().filter(|v| *v <= 999)
}

struct Builder<'a> {
    toks: &'a [Tok],
}

impl Builder<'_> {
    fn held(&self, idx: usize) -> bool {
        idx + 1 == self.toks.len() && self.toks[idx].ext()
    }

    fn with_range(
        &self,
        form: Form,
        chapter: Option<u16>,
        v: u16,
        v_idx: usize,
        end: usize,
        chapter_kw: bool,
    ) -> Addr {
        match range_at(self.toks, v_idx + 1, end, v) {
            Some((e, next)) => Addr {
                form,
                chapter,
                verse: Some(v),
                end: Some(e),
                chapter_kw,
                held: self.held(next - 1),
                next,
            },
            None => Addr {
                form,
                chapter,
                verse: Some(v),
                end: None,
                chapter_kw,
                held: self.held(v_idx),
                next: v_idx + 1,
            },
        }
    }

    /// A chapter said before its book: "chapter C [verse V] of <book>", "verse V of chapter C of
    /// <book>" (DET-24a). Looks back from the book at `book_start` over tokens not yet `used`;
    /// returns the address and the index it starts at.
    fn leading_chapter(
        &self,
        book_start: usize,
        used: &[bool],
        ex: &dyn Exists,
    ) -> Option<(usize, Addr)> {
        let toks = self.toks;
        let of = book_start.checked_sub(1).filter(|&i| is_of(toks, i))?;
        let floor = (0..of)
            .rev()
            .find(|&i| used[i] || toks[i] == Tok::Stop)
            .map_or(0, |i| i + 1);
        (floor..of)
            .filter(|&i| toks[i].is_word("chapter") || is_verse_kw(toks, i))
            .find_map(|i| {
                let a = self.addr(i, of, None, ex)?;
                (a.chapter.is_some() && skip_commas(toks, a.next, of) == of).then_some((i, a))
            })
    }

    /// An address starting at `p` (after any introduction), bounded by `end`.
    fn addr(&self, p: usize, end: usize, book: Option<u8>, ex: &dyn Exists) -> Option<Addr> {
        let toks = self.toks;
        let p = skip_commas(toks, p, end);
        if p >= end {
            return None;
        }
        if toks[p].is_word("chapter") {
            let q = skip_commas(toks, p + 1, end);
            let c = num_at(toks, q, end)?;
            if toks.get(q + 1) == Some(&Tok::Colon)
                && let Some(v) = num_at(toks, q + 2, end)
            {
                return Some(self.with_range(Form::Colon, Some(c), v, q + 2, end, true));
            }
            // "chapter C … verse V" within 15 tokens.
            let mut j = q + 1;
            while j < end && j <= q + 15 {
                if is_verse_kw(toks, j) {
                    let r = skip_verse_kws(toks, j, end);
                    if let Some(v) = num_at(toks, r, end) {
                        return Some(self.with_range(Form::ChapterKw, Some(c), v, r, end, true));
                    }
                    break;
                }
                if toks[j].is_word("chapter") {
                    break;
                }
                j += 1;
            }
            // "chapter C V"
            let r = skip_commas(toks, q + 1, end);
            if let Some(v) = num_at(toks, r, end) {
                return Some(self.with_range(Form::ChapterKw, Some(c), v, r, end, true));
            }
            return Some(Addr {
                form: Form::ChapterOnly,
                chapter: Some(c),
                verse: None,
                end: None,
                chapter_kw: true,
                held: self.held(q),
                next: q + 1,
            });
        }
        if is_verse_kw(toks, p) {
            let r = skip_verse_kws(toks, p, end);
            let v = num_at(toks, r, end)?;
            let mut a = self.with_range(Form::VerseOnly, None, v, r, end, false);
            // "verse V of chapter C"
            if is_of(toks, a.next)
                && is_word(toks, a.next + 1, "chapter")
                && let Some(c) = num_at(toks, a.next + 2, end)
            {
                a.form = Form::ChapterKw;
                a.chapter = Some(c);
                a.chapter_kw = true;
                a.held = self.held(a.next + 2);
                a.next += 3;
            }
            return Some(a);
        }
        let a = num_at(toks, p, end)?;
        // C:V
        if toks.get(p + 1) == Some(&Tok::Colon)
            && let Some(v) = num_at(toks, p + 2, end)
        {
            let addr = self.with_range(Form::Colon, Some(a), v, p + 2, end, false);
            return (!is_time(toks, p, addr.next)).then_some(addr);
        }
        // C verse V
        if p + 1 < end && is_verse_kw(toks, p + 1) {
            let r = skip_verse_kws(toks, p + 1, end);
            if let Some(v) = num_at(toks, r, end) {
                return Some(self.with_range(Form::NumVerse, Some(a), v, r, end, false));
            }
        }
        // C V / C and V / A B verse V
        let and = usize::from(is_word(toks, p + 1, "and"));
        let b_idx = p + 1 + and;
        if let Some(b) = num_at(toks, b_idx, end) {
            if and == 0 && b_idx + 1 < end && is_verse_kw(toks, b_idx + 1) {
                let r = skip_verse_kws(toks, b_idx + 1, end);
                if let Some(v) = num_at(toks, r, end) {
                    // Split chapter: joined only if the result exists (DET-25, "Jude 9 9" ≠ Jude 99).
                    if let (Some(book), Some(ab)) = (book, concat(a, b))
                        && ex.verse(book, ab, v)
                    {
                        return Some(self.with_range(Form::NumVerse, Some(ab), v, r, end, false));
                    }
                    let mut addr = self.with_range(Form::Pair, Some(a), b, b_idx, end, false);
                    addr.next = addr.next.max(r + 1);
                    return Some(addr);
                }
            }
            let addr = self.with_range(Form::Pair, Some(a), b, b_idx, end, false);
            // DET-26: "Psalm one nineteen" → Psalm 119 when 1:19 does not exist.
            if and == 0
                && addr.end.is_none()
                && let (Some(book), Some(ab)) = (book, concat(a, b))
                && !ex.verse(book, a, b)
                && ex.chapter(book, ab)
            {
                return Some(Addr {
                    form: Form::ChapterOnly,
                    chapter: Some(ab),
                    verse: None,
                    end: None,
                    chapter_kw: false,
                    held: self.held(b_idx),
                    next: b_idx + 1,
                });
            }
            return Some(addr);
        }
        // "C … verse V" within 10 filler tokens ("Romans 8 and let's look at verse 28").
        let mut j = p + 1;
        while j < end && j <= p + 10 {
            if toks[j].is_num()
                || matches!(toks[j], Tok::Stop | Tok::Colon)
                || toks[j].is_word("chapter")
            {
                break;
            }
            if is_verse_kw(toks, j) {
                let r = skip_verse_kws(toks, j, end);
                if let Some(v) = num_at(toks, r, end) {
                    return Some(self.with_range(Form::NumVerse, Some(a), v, r, end, false));
                }
                break;
            }
            j += 1;
        }
        Some(Addr {
            form: Form::ChapterOnly,
            chapter: Some(a),
            verse: None,
            end: None,
            chapter_kw: false,
            held: self.held(p),
            next: p + 1,
        })
    }
}

/// One short introduction allowed between a book and its address (DET-24).
const INTROS: &[&str] = &["gospel", "epistle", "letter", "in"];

/// Words allowed in a "numeric" sentence, where a bare number pair is a correction (DET-31).
const NUMERIC_OK: &[&str] = &[
    "verse", "verses", "chapter", "and", "oh", "sorry", "no", "i", "mean", "meant", "rather", "um",
    "uh", "so", "okay", "ok",
];

fn correction_at(toks: &[Tok], i: usize, books: &[BookSpan]) -> bool {
    match toks[i].word() {
        Some("sorry" | "rather") => true,
        Some("i") => toks
            .get(i + 1)
            .is_some_and(|t| t.is_word("mean") || t.is_word("meant")),
        Some("no") => {
            let j = skip_commas(toks, i + 1, toks.len());
            j > i + 1
                && (books.iter().any(|b| b.start == j)
                    || is_word(toks, j, "chapter")
                    || toks.get(j).is_some_and(Tok::is_num))
        }
        _ => false,
    }
}

/// Words before "verse" that leave it waiting for its number ("look at verse", "reading from
/// verse"). "that verse" and "the next verse" talk about a verse instead.
const VERSE_LEADS: &[&str] = &[
    "at", "from", "to", "in", "is", "and", "with", "on", "now", "read", "reading", "go",
];

/// The utterance stops right after "verse", before the number was heard.
pub fn ends_open(toks: &[Tok]) -> bool {
    let n = toks.len();
    n > 0
        && is_verse_kw(toks, n - 1)
        && match n.checked_sub(2).map(|i| &toks[i]) {
            None | Some(Tok::Num { .. } | Tok::Stop | Tok::Comma) => true,
            Some(Tok::Word { w, .. }) => VERSE_LEADS.contains(&w.as_str()),
            Some(_) => false,
        }
}

/// Parse one utterance. `verse_open`: the one before it ended on an open "verse", so a number that
/// opens this one is that verse.
pub fn analyse(toks: &[Tok], verse_open: bool, ex: &dyn Exists) -> Analysis {
    let b = Builder { toks };
    let n = toks.len();
    // next_stop[i]: index of the first Stop at or after i (n when none).
    let mut next_stop = vec![n; n + 1];
    for i in (0..n).rev() {
        next_stop[i] = if toks[i] == Tok::Stop {
            i
        } else {
            next_stop[i + 1]
        };
    }
    let stop_after = |i: usize| next_stop[i.min(n)];
    let mut spans = books::find_exact(toks);
    let mut fuzzy_addrs = Vec::new();
    if spans.is_empty() {
        spans = books::find_fuzzy(toks, |e| {
            b.addr(e, stop_after(e), None, ex)
                .is_some_and(|a| a.is_full())
        });
        for s in &spans {
            fuzzy_addrs.push(b.addr(s.end, stop_after(s.end), Some(s.book), ex));
        }
    }
    let mut consumed = vec![false; n];
    let mut items = Vec::new();
    for (k, s) in spans.iter().enumerate() {
        let seg_end = spans
            .get(k + 1)
            .map_or(n, |next| next.start)
            .min(stop_after(s.end));
        for c in consumed.iter_mut().take(s.end).skip(s.start) {
            *c = true;
        }
        let mut addr = if s.fuzzy {
            fuzzy_addrs[k].filter(|a| a.is_full())
        } else {
            b.addr(s.end, seg_end, Some(s.book), ex).or_else(|| {
                let intro = toks
                    .get(s.end)
                    .and_then(Tok::word)
                    .is_some_and(|w| INTROS.contains(&w));
                if intro {
                    b.addr(s.end + 1, seg_end, Some(s.book), ex)
                } else {
                    None
                }
            })
        };
        if s.fuzzy && addr.is_none() {
            continue; // a fuzzy name without a full address is ignored entirely (DET-22)
        }
        // "chapter C of <book>": the book's own chapter, when it has one, wins.
        if addr.is_none_or(|a| a.chapter.is_none())
            && let Some((from, lead)) = b.leading_chapter(s.start, &consumed, ex)
        {
            for c in consumed.iter_mut().take(s.start).skip(from) {
                *c = true;
            }
            addr = Some(match addr {
                Some(verse) => Addr {
                    form: Form::ChapterKw,
                    chapter: lead.chapter,
                    chapter_kw: true,
                    ..verse
                },
                None => Addr {
                    held: false,
                    next: s.end,
                    ..lead
                },
            });
        }
        if let Some(a) = addr {
            for c in consumed.iter_mut().take(a.next.min(n)).skip(s.end) {
                *c = true;
            }
        }
        items.push(Item::Mention {
            pos: s.start,
            kind: MentionKind::Book {
                book: s.book,
                fuzzy: s.fuzzy,
                addr,
            },
        });
    }
    for (i, used) in consumed.iter().enumerate() {
        if !used && correction_at(toks, i, &spans) {
            items.push(Item::Correct { pos: i });
        }
    }
    // Book-less addresses, sentence by sentence.
    let mut start = 0;
    while start < n {
        let end = stop_after(start);
        let free: Vec<usize> = (start..end).filter(|&i| !consumed[i]).collect();
        let numeric = free.iter().all(|&i| match &toks[i] {
            Tok::Word { w, .. } => NUMERIC_OK.contains(&w.as_str()),
            Tok::Ord(_) => false,
            _ => true,
        });
        let num_count = free.iter().filter(|&&i| toks[i].is_num()).count();
        let mut i = start;
        while i < end {
            if consumed[i] {
                i += 1;
                continue;
            }
            let keyword = toks[i].is_word("chapter") || is_verse_kw(toks, i);
            if !keyword && !toks[i].is_num() {
                i += 1;
                continue;
            }
            let bound = (i..end).find(|&k| consumed[k]).unwrap_or(end);
            let mut found: Option<Addr> = None;
            if keyword {
                found = b.addr(i, bound, None, ex);
            } else if i == 0
                && verse_open
                && toks.get(1) != Some(&Tok::Colon)
                && !is_verse_kw(toks, 1)
            {
                found = num_at(toks, 0, bound)
                    .map(|v| b.with_range(Form::VerseOnly, None, v, 0, bound, false));
            } else if toks[i].is_num() {
                let colon = toks.get(i + 1) == Some(&Tok::Colon);
                let verse_next = i + 1 < bound && is_verse_kw(toks, i + 1);
                let pair = numeric && num_count == 2;
                if colon || verse_next || pair {
                    found = b.addr(i, bound, None, ex).filter(|a| match a.form {
                        Form::Colon => colon,
                        Form::NumVerse => true,
                        Form::Pair => pair,
                        _ => false,
                    });
                    // Counting ("1 2 3 go") arrives as "1 2" first: whether two numbers are a
                    // pair is known only once the sentence is whole.
                    if let Some(a) = &mut found
                        && a.form == Form::Pair
                    {
                        a.held = true;
                    }
                }
                if found.is_none()
                    && i == 0
                    && matches!(toks.get(1), None | Some(Tok::Stop | Tok::Comma))
                    && let Some(v) = num_at(toks, 0, n)
                {
                    items.push(Item::Mention {
                        pos: 0,
                        // Always held on a partial: every utterance that opens with a number
                        // ("3 things stand out") first arrives as that number alone, and must
                        // not complete a parked reference before the rest is heard.
                        kind: MentionKind::BareNum { n: v, held: true },
                    });
                    consumed[0] = true;
                    i += 1;
                    continue;
                }
            }
            match found {
                Some(a) => {
                    for c in consumed.iter_mut().take(a.next.min(n)).skip(i) {
                        *c = true;
                    }
                    items.push(Item::Mention {
                        pos: i,
                        kind: MentionKind::Bookless(a),
                    });
                    i = a.next.max(i + 1);
                }
                None => i += 1,
            }
        }
        start = end + 1;
    }
    items.sort_by_key(Item::pos);
    Analysis {
        items,
        books: spans,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tokenize;

    struct All;
    impl Exists for All {
        fn chapter(&self, _: u8, _: u16) -> bool {
            true
        }
        fn verse(&self, _: u8, c: u16, v: u16) -> bool {
            c != 1 || v <= 6
        }
    }

    fn first_addr(text: &str) -> Addr {
        let a = analyse(&tokenize(text), false, &All);
        for it in a.items {
            if let Item::Mention {
                kind: MentionKind::Book { addr: Some(a), .. } | MentionKind::Bookless(a),
                ..
            } = it
            {
                return a;
            }
        }
        panic!("no address in {text:?}");
    }

    #[test]
    fn forms() {
        let a = first_addr("Romans 8:28-30 together");
        assert_eq!(
            (a.form, a.chapter, a.verse, a.end),
            (Form::Colon, Some(8), Some(28), Some(30))
        );
        let a = first_addr("Isaiah chapter fifty three verse five");
        assert_eq!(
            (a.form, a.chapter, a.verse),
            (Form::ChapterKw, Some(53), Some(5))
        );
        let a = first_addr("Romans 8 and let's look at verse 28");
        assert_eq!(
            (a.form, a.chapter, a.verse),
            (Form::NumVerse, Some(8), Some(28))
        );
        let a = first_addr("Isaiah 45 and 19");
        assert_eq!(
            (a.form, a.chapter, a.verse),
            (Form::Pair, Some(45), Some(19))
        );
        let a = first_addr("Psalm one nineteen");
        assert_eq!((a.form, a.chapter), (Form::ChapterOnly, Some(119)));
        let a = first_addr("John 3 verse twenty");
        assert!(a.held);
    }

    #[test]
    fn times_are_not_references() {
        let a = analyse(&tokenize("the service starts at 10:30"), false, &All);
        assert!(a.items.is_empty());
        let a = analyse(&tokenize("10:30 am tomorrow"), false, &All);
        assert!(a.items.is_empty(), "{:?}", a.items);
    }
}
