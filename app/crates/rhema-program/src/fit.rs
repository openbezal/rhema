//! Shrink-to-fit (OUT-05) and long-verse paging (OUT-06, OUT-09, OUT-10).

use std::ops::Range;

use crate::measure::{Measurer, Resolved};

/// Text with the byte ranges of its inline verse numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct PageText {
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

impl PageText {
    pub fn plain(text: impl Into<String>) -> Self {
        PageText { text: text.into(), marks: Vec::new() }
    }

    /// Join verses into one body; numbers are glued to the first word with a no-break space so a
    /// number never ends a line or a page.
    pub fn from_verses<'a>(verses: impl IntoIterator<Item = (u16, &'a str)>, numbers: bool) -> PageText {
        let mut out = PageText::default();
        for (n, text) in verses {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if !out.text.is_empty() {
                out.text.push(' ');
            }
            if numbers {
                let start = out.text.len();
                out.text.push_str(&n.to_string());
                out.marks.push(start..out.text.len());
                out.text.push('\u{00A0}');
            }
            out.text.push_str(text);
        }
        out
    }

    /// The sub-page covering `bytes` of this text, with marks re-based.
    pub fn slice(&self, bytes: Range<usize>) -> PageText {
        let text = self.text.get(bytes.clone()).unwrap_or_default().to_owned();
        let marks = self
            .marks
            .iter()
            .filter(|m| m.start >= bytes.start && m.end <= bytes.end)
            .map(|m| (m.start - bytes.start)..(m.end - bytes.start))
            .collect();
        PageText { text, marks }
    }

    pub fn uppercased(&self) -> PageText {
        // Uppercasing can change byte lengths; only ASCII-safe marks (digits) survive unchanged
        // when the text is ASCII, otherwise marks are dropped rather than misplaced.
        let up = self.text.to_uppercase();
        let marks = if up.len() == self.text.len() { self.marks.clone() } else { Vec::new() };
        PageText { text: up, marks }
    }
}

/// Word byte ranges (split on ASCII whitespace; NBSP keeps numbers attached).
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        if c.is_ascii_whitespace() {
            if let Some(s) = start.take() {
                out.push(s..i);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

/// Whether `text` fits in `w × h` at `style`.
pub fn fits(m: &dyn Measurer, text: &str, marks: &[Range<usize>], style: &Resolved, w: f32, h: f32) -> bool {
    let (tw, th) = m.measure(text, marks, style, w);
    tw <= w + 0.5 && th <= h + 0.5
}

/// Result of fitting one text into a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub size: f32,
    /// Whether the text fits at `size` (false only at the floor with `Shrink`).
    pub fits: bool,
}

/// The largest size in `[min, max]` (0.5 px steps) at which `text` fits; if it does not fit at
/// `min`, returns `min` with `fits = false`.
pub fn fit_size(m: &dyn Measurer, text: &PageText, style: &Resolved, w: f32, h: f32, min: f32, max: f32) -> Fit {
    let max = max.max(min);
    let ok = |s: f32| fits(m, &text.text, &text.marks, &style.at(s), w, h);
    if ok(max) {
        return Fit { size: max, fits: true };
    }
    if !ok(min) {
        return Fit { size: min, fits: false };
    }
    // Binary search on half-pixel steps: lo fits, hi does not.
    let (mut lo, mut hi) = ((min * 2.0).floor() as i32, (max * 2.0).ceil() as i32);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if ok(mid as f32 / 2.0) { lo = mid } else { hi = mid }
    }
    Fit { size: (lo as f32 / 2.0).max(min), fits: true }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Boundary {
    Sentence,
    Clause,
    /// Before a word that begins a new phrase: "the deputies | and rulers".
    Phrase,
    Word,
    /// After a word that belongs with the next one: "rulers of | the provinces".
    Tied,
}

/// English words that begin a phrase, and ones that lean on the word after them. Other languages
/// have few of these spellings, and there the places to break are simply all alike.
const BEGINS: &[&str] = &[
    "and", "or", "but", "nor", "for", "that", "which", "who", "whom", "whose", "unto", "into", "from", "with", "in", "on", "by",
    "upon", "through", "against", "among", "before", "after", "when", "while", "until", "till", "because", "according", "as", "if",
    "lest", "then", "where", "therefore", "to", "at", "over", "under", "without", "than",
];
const LEANS: &[&str] = &[
    "a", "an", "the", "of", "and", "or", "but", "nor", "for", "that", "which", "who", "whom", "whose", "unto", "into", "from", "with",
    "in", "on", "by", "upon", "through", "against", "among", "before", "after", "when", "while", "until", "till", "because", "as",
    "if", "lest", "where", "to", "at", "over", "under", "without", "than", "my", "thy", "your", "his", "her", "its", "our", "their",
    "this", "these", "those", "shall", "will", "is", "are", "was", "were", "be", "been", "hath", "has", "have", "had", "not", "no",
    "every", "all", "i", "he", "she", "they", "we", "ye", "thou", "o",
];

fn is_one_of(list: &[&str], word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    list.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// How good a place to break there is after each word.
fn boundaries(text: &str, ws: &[Range<usize>]) -> Vec<Boundary> {
    let word = |r: &Range<usize>| text.get(r.clone()).unwrap_or_default();
    ws.iter()
        .enumerate()
        .map(|(i, r)| match boundary_after(word(r)) {
            Boundary::Word if is_one_of(LEANS, word(r)) => Boundary::Tied,
            Boundary::Word if ws.get(i + 1).is_some_and(|n| is_one_of(BEGINS, word(n))) => Boundary::Phrase,
            b => b,
        })
        .collect()
}

fn boundary_after(word: &str) -> Boundary {
    let trimmed = word.trim_end_matches(['"', '\'', '”', '’', ')', ']', '»']);
    match trimmed.chars().last() {
        Some('.' | '!' | '?' | '。' | '！' | '？') => Boundary::Sentence,
        Some(',' | ';' | ':' | '—' | '–' | '，' | '；' | '：') => Boundary::Clause,
        _ => Boundary::Word,
    }
}

/// Split `text` into the fewest balanced pages that each fit `w × h` at `style` (the minimum
/// size). Breaks prefer sentence, then clause, then word boundaries; never mid-word; never a
/// one-word last page. Returns byte ranges into `text.text`.
pub fn paginate(m: &dyn Measurer, text: &PageText, style: &Resolved, w: f32, h: f32) -> Vec<Range<usize>> {
    paginate_min(m, text, style, w, h, 1)
}

/// Like [`paginate`], but with at least `min_pages` pages (as far as there are words), for
/// when another output showing the same pages has less room than this one.
pub fn paginate_min(m: &dyn Measurer, text: &PageText, style: &Resolved, w: f32, h: f32, min_pages: usize) -> Vec<Range<usize>> {
    let ws = words(&text.text);
    let n = ws.len();
    let whole = 0..text.text.len();
    if n == 0 {
        return vec![whole];
    }
    let min_pages = min_pages.clamp(1, n);
    let span = |i: usize, j: usize| ws[i].start..ws[j - 1].end;
    let page_fits = |i: usize, j: usize| {
        let r = span(i, j);
        let sub = text.slice(r);
        fits(m, &sub.text, &sub.marks, style, w, h)
    };
    let all_fits = page_fits(0, n);
    if all_fits && min_pages == 1 {
        return vec![whole];
    }
    let chars: Vec<usize> = ws.iter().map(|r| text.text.get(r.clone()).map_or(0, |s| s.chars().count())).collect();
    let mut prefix = vec![0usize; n + 1];
    for k in 0..n {
        prefix[k + 1] = prefix[k] + chars[k] + 1;
    }
    let bounds: Vec<Boundary> = boundaries(&text.text, &ws);
    let ranges = |pages: &[(usize, usize)]| pages.iter().map(|&(i, j)| span(i, j)).collect::<Vec<_>>();
    if all_fits {
        // Everything fits one page; it is split only because `min_pages` asks for more.
        return ranges(&split_pages(n, &vec![n; n], &prefix, &bounds, min_pages));
    }

    // Fast path: this runs on the compositor thread, where a Clear or Black waits behind it, so
    // the text is shaped once (word by word) and page capacities come from a wrap model instead
    // of re-measuring the rest of the text for every word. The model is only a guess, so every
    // page it yields is checked with the real measurer; a miss retries with a line to spare.
    if let Some(model) = WrapModel::new(m, text, &ws, style, w, h) {
        for spare in 0..2 {
            let Some(max_end) = model.max_end(spare) else { break };
            let pages = split_pages(n, &max_end, &prefix, &bounds, min_pages);
            // A single word gets its own page even if it overflows: nothing to verify.
            if pages.iter().all(|&(i, j)| j - i == 1 || page_fits(i, j)) {
                return ranges(&pages);
            }
        }
    }

    // Exact path: max_end[i] is the furthest j such that words i..j fit (at least i+1: a single
    // word always gets its own page even if it overflows).
    let mut max_end = vec![0usize; n];
    for (i, slot) in max_end.iter_mut().enumerate() {
        let (mut lo, mut hi) = (i + 1, n);
        if page_fits(i, hi) {
            *slot = hi;
            continue;
        }
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if page_fits(i, mid) { lo = mid } else { hi = mid }
        }
        *slot = lo;
    }
    ranges(&split_pages(n, &max_end, &prefix, &bounds, min_pages))
}

/// Pages as `(first word, end word)` given how far a page starting at each word may reach:
/// the fewest pages (but at least `min_pages`), balanced, breaking at the best boundaries.
fn split_pages(n: usize, max_end: &[usize], prefix: &[usize], bounds: &[Boundary], min_pages: usize) -> Vec<(usize, usize)> {
    let mut greedy = 0usize;
    let mut i = 0usize;
    while i < n {
        i = max_end[i];
        greedy += 1;
    }
    let fewest = greedy.max(min_pages).min(n);
    for pages in fewest..=(fewest + 2).min(n) {
        if let Some(breaks) = balanced(n, pages, max_end, prefix, bounds) {
            let mut out = Vec::with_capacity(pages);
            let mut start = 0usize;
            for &end in &breaks {
                out.push((start, end));
                start = end;
            }
            return out;
        }
    }
    // Fallback: greedy pages (always feasible).
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < n {
        let j = max_end[i];
        out.push((i, j));
        i = j;
    }
    out
}

/// A cheap model of the text wrapper: each distinct word is measured once, lines are filled
/// greedily from those widths, and a page holds as many lines as the measured line height
/// allows. Used to guess page capacities; [`paginate`] verifies every page it produces.
struct WrapModel {
    /// `next[i]`: the first word of the following line when a line starts at word `i`.
    next: Vec<usize>,
    /// Lines that fit in one page.
    lines: usize,
}

impl WrapModel {
    fn new(m: &dyn Measurer, text: &PageText, ws: &[Range<usize>], style: &Resolved, w: f32, h: f32) -> Option<WrapModel> {
        // Wide enough that nothing wraps: a word's natural width.
        const UNWRAPPED: f32 = 1.0e7;
        let n = ws.len();
        let mut seen: std::collections::HashMap<&str, f32> = std::collections::HashMap::new();
        let mut widths = Vec::with_capacity(n);
        for r in ws {
            let word = text.text.get(r.clone())?;
            // A word carrying a verse number is measured with its mark (smaller size).
            let width = if text.marks.iter().any(|mk| mk.start < r.end && mk.end > r.start) {
                let sub = text.slice(r.clone());
                m.measure(&sub.text, &sub.marks, style, UNWRAPPED).0
            } else if let Some(&known) = seen.get(word) {
                known
            } else {
                let width = m.measure(word, &[], style, UNWRAPPED).0;
                seen.insert(word, width);
                width
            };
            widths.push(width);
        }
        let space = (m.measure("x x", &[], style, UNWRAPPED).0 - 2.0 * m.measure("x", &[], style, UNWRAPPED).0).max(0.0);
        let mut next = vec![n; n];
        for (i, slot) in next.iter_mut().enumerate() {
            let mut used = widths[i];
            let mut k = i + 1;
            while k < n && used + space + widths[k] <= w + 0.01 {
                used += space + widths[k];
                k += 1;
            }
            *slot = k;
        }
        // Line height from the real measurer: the whole text's height over its modelled lines.
        let mut total_lines = 0usize;
        let mut i = 0usize;
        while i < n {
            i = next[i];
            total_lines += 1;
        }
        let total_h = m.measure(&text.text, &text.marks, style, w).1;
        let line_h = total_h / total_lines as f32;
        if !(line_h.is_finite() && line_h > 0.0) {
            return None;
        }
        let lines = ((h + 0.5) / line_h).floor();
        Some(WrapModel { next, lines: if lines.is_finite() && lines > 0.0 { lines as usize } else { 0 } })
    }

    /// How far a page starting at each word reaches with `spare` lines left unused. `None`
    /// when sparing lines leaves no room at all.
    fn max_end(&self, spare: usize) -> Option<Vec<usize>> {
        if spare > 0 && self.lines <= spare {
            return None;
        }
        let lines = self.lines - spare.min(self.lines);
        let n = self.next.len();
        Some(
            (0..n)
                .map(|i| {
                    let mut j = i;
                    for _ in 0..lines {
                        if j >= n {
                            break;
                        }
                        j = self.next[j];
                    }
                    j.max(i + 1)
                })
                .collect(),
        )
    }
}

/// DP over word boundaries for exactly `pages` pages. Returns page end indices.
fn balanced(n: usize, pages: usize, max_end: &[usize], prefix: &[usize], bounds: &[Boundary]) -> Option<Vec<usize>> {
    let total = prefix[n] as f64;
    let avg = total / pages as f64;
    let penalty = |j: usize| -> f64 {
        if j == n {
            return 0.0;
        }
        match bounds[j - 1] {
            Boundary::Sentence => 0.0,
            Boundary::Clause => 0.25 * avg,
            // Far behind punctuation, so these only decide when no comma or full stop fits. Measured
            // on every long verse of the bundled Bibles: a phrase that competes with a comma makes
            // the splits worse.
            Boundary::Phrase => 0.9 * avg,
            Boundary::Word => 1.05 * avg,
            Boundary::Tied => 1.3 * avg,
        }
    };
    const INF: f64 = f64::INFINITY;
    // dp[k][j]: best cost of words 0..j in k pages.
    let mut dp = vec![vec![INF; n + 1]; pages + 1];
    let mut back = vec![vec![0usize; n + 1]; pages + 1];
    dp[0][0] = 0.0;
    for k in 1..=pages {
        for i in 0..n {
            let base = dp[k - 1][i];
            if !base.is_finite() {
                continue;
            }
            for j in (i + 1)..=max_end[i] {
                if j == n && j - i == 1 && n > 1 {
                    continue; // never a one-word last page
                }
                if k == pages && j != n {
                    continue;
                }
                let len = (prefix[j] - prefix[i]) as f64;
                let cost = base + (len - avg).powi(2) / avg.max(1.0) + penalty(j);
                if cost < dp[k][j] {
                    dp[k][j] = cost;
                    back[k][j] = i;
                }
            }
        }
    }
    if !dp[pages][n].is_finite() {
        return None;
    }
    let mut ends = Vec::with_capacity(pages);
    let mut j = n;
    for k in (1..=pages).rev() {
        ends.push(j);
        j = back[k][j];
    }
    ends.reverse();
    Some(ends)
}

/// Split `secondary` into the same number of pages as `primary_pages` (byte ranges into
/// `primary`), at proportional word positions snapped to nearby punctuation (OUT-10).
pub fn split_like(primary: &PageText, primary_pages: &[Range<usize>], secondary: &PageText) -> Vec<Range<usize>> {
    let sw = words(&secondary.text);
    let pages = primary_pages.len();
    if pages <= 1 || sw.len() < pages {
        let whole = 0..secondary.text.len();
        return vec![whole];
    }
    let pw = words(&primary.text);
    let total_p = pw.len().max(1) as f64;
    let ns = sw.len();
    let bounds: Vec<Boundary> = boundaries(&secondary.text, &sw);
    let mut ends = Vec::with_capacity(pages);
    let mut prev = 0usize;
    for (k, page) in primary_pages.iter().enumerate().take(pages - 1) {
        let p_end_words = pw.iter().take_while(|r| r.end <= page.end).count() as f64;
        let ideal = ((p_end_words / total_p) * ns as f64).round() as usize;
        // Leave at least one word per remaining page and two on the last.
        let remaining = pages - k - 1;
        let lo = prev + 1;
        let hi = ns.saturating_sub(remaining + 1).max(lo);
        let ideal = ideal.clamp(lo, hi);
        // Nearest sentence end, else nearest clause end, else the proportional word, within ±3.
        let best = (ideal.saturating_sub(3)..=ideal + 3)
            .filter(|&c| c >= lo && c <= hi && c > 0)
            .min_by_key(|&c| (bounds[c - 1], c.abs_diff(ideal)))
            .unwrap_or(ideal);
        ends.push(best);
        prev = best;
    }
    ends.push(ns);
    let mut out = Vec::with_capacity(pages);
    let mut start = 0usize;
    for (k, &end) in ends.iter().enumerate() {
        let s = if k == 0 { 0 } else { sw[start].start };
        let e = if end == ns { secondary.text.len() } else { sw[end - 1].end };
        out.push(s..e);
        start = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::MonoMeasurer;

    fn style(size: f32) -> Resolved {
        Resolved { family: None, size, weight: 400.0, italic: false, line_height: 1.0, tracking: 0.0, mark_scale: 0.6 }
    }

    // Esther 8:9 (KJV): the classic overflow case (#66/#67).
    const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";

    #[test]
    fn fit_shrinks_to_the_largest_size_that_fits() {
        let m = MonoMeasurer;
        let t = PageText::plain("For God so loved the world");
        // 26 chars at size s: width 13s. In 520 px wide, 1 line tall (s px): s = 40 fits one line.
        let f = fit_size(&m, &t, &style(100.0), 520.0, 60.0, 10.0, 100.0);
        assert!(f.fits);
        assert!(f.size <= 60.0 && f.size >= 40.0, "{f:?}");
        assert!(fits(&m, &t.text, &[], &style(f.size), 520.0, 60.0));
        assert!(!fits(&m, &t.text, &[], &style(f.size + 0.5), 520.0, 60.0) || f.size == 100.0);
    }

    #[test]
    fn fit_reports_overflow_at_minimum() {
        let f = fit_size(&MonoMeasurer, &PageText::plain(ESTHER_8_9), &style(72.0), 800.0, 200.0, 40.0, 72.0);
        assert!(!f.fits);
        assert_eq!(f.size, 40.0);
    }

    #[test]
    fn short_text_is_one_page() {
        let t = PageText::plain("Jesus wept.");
        assert_eq!(paginate(&MonoMeasurer, &t, &style(40.0), 1000.0, 400.0), vec![0..t.text.len()]);
    }

    #[test]
    fn esther_pages_are_balanced_and_break_cleanly() {
        let t = PageText::plain(ESTHER_8_9);
        let st = style(40.0);
        let (w, h) = (1600.0, 260.0);
        let pages = paginate(&MonoMeasurer, &t, &st, w, h);
        assert!(pages.len() >= 2, "{pages:?}");
        // Covers every word exactly once, in order.
        let joined: Vec<&str> = pages.iter().flat_map(|r| t.text[r.clone()].split_ascii_whitespace()).collect();
        assert_eq!(joined, t.text.split_ascii_whitespace().collect::<Vec<_>>());
        for (k, r) in pages.iter().enumerate() {
            let page = &t.text[r.clone()];
            assert!(fits(&MonoMeasurer, page, &[], &st, w, h), "page {k} overflows: {page}");
            assert!(!page.starts_with(' ') && !page.ends_with(' '));
            if k + 1 < pages.len() {
                let last = page.split_ascii_whitespace().last().unwrap();
                assert!(matches!(last.chars().last(), Some(',' | ';' | '.' | ':')), "page {k} should end at punctuation: …{last}");
            }
        }
        assert!(t.text[pages.last().unwrap().clone()].split_ascii_whitespace().count() > 1);
        let lens: Vec<usize> = pages.iter().map(|r| r.len()).collect();
        let (mn, mx) = (*lens.iter().min().unwrap(), *lens.iter().max().unwrap());
        assert!(mx < mn * 3, "pages should be balanced: {lens:?}");
    }

    #[test]
    fn without_punctuation_a_page_ends_where_a_phrase_does() {
        let t = "Then were called the scribes and the lieutenants and the deputies and the rulers of the provinces which are from India unto Ethiopia";
        let ws = words(t);
        let ends: Vec<_> = boundaries(t, &ws).into_iter().zip(&ws).map(|(b, r)| (&t[r.clone()], b)).collect();
        assert!(ends.contains(&("deputies", Boundary::Phrase)) && ends.contains(&("of", Boundary::Tied)) && ends.contains(&("the", Boundary::Tied)));
        let st = style(40.0);
        for w in (700..1500).step_by(25) {
            let pages = paginate(&MonoMeasurer, &PageText::plain(t), &st, w as f32, 100.0);
            for r in &pages[..pages.len() - 1] {
                let last = t[r.clone()].split(' ').next_back().unwrap();
                assert!(!["the", "of", "and", "unto", "from"].contains(&last), "{w} wide: …{last} |");
            }
        }
    }

    #[test]
    fn never_a_one_word_last_page() {
        // Each line holds 10 chars; two lines per page → greedy would leave "z" alone.
        let t = PageText::plain("aaaa bbbb cccc dddd z");
        let pages = paginate(&MonoMeasurer, &t, &style(10.0), 50.0, 20.0);
        let last = &t.text[pages.last().unwrap().clone()];
        assert!(last.split_ascii_whitespace().count() >= 2, "{pages:?}");
    }

    #[test]
    fn verse_numbers_stay_with_their_words() {
        let t = PageText::from_verses([(16, "For God so loved the world."), (17, "For God sent not his Son.")], true);
        assert_eq!(&t.text[t.marks[0].clone()], "16");
        assert_eq!(&t.text[t.marks[1].clone()], "17");
        let ws = words(&t.text);
        assert!(t.text[ws[0].clone()].starts_with("16\u{a0}For"));
        let pages = paginate(&MonoMeasurer, &t, &style(10.0), 150.0, 20.0);
        for r in &pages {
            let p = t.slice(r.clone());
            for m in &p.marks {
                assert!(p.text[m.clone()].chars().all(|c| c.is_ascii_digit()));
            }
        }
    }

    /// Counts how much text a paging run asks the measurer to shape.
    struct Counting<M> {
        inner: M,
        bytes: std::cell::Cell<usize>,
    }

    impl<M: Measurer> Measurer for Counting<M> {
        fn measure(&self, text: &str, marks: &[Range<usize>], style: &Resolved, max_width: f32) -> (f32, f32) {
            self.bytes.set(self.bytes.get() + text.len());
            self.inner.measure(text, marks, style, max_width)
        }
        fn lines(&self, text: &str, style: &Resolved, max_width: f32) -> usize {
            self.bytes.set(self.bytes.get() + text.len());
            self.inner.lines(text, style, max_width)
        }
    }

    /// Paging runs on the compositor thread, so its cost is time a Clear or Black waits behind.
    /// It used to shape the rest of the text for every word (quadratic): a whole chapter took
    /// 20 s with the real text system. The work must stay proportional to the text.
    #[test]
    fn paging_a_whole_chapter_shapes_a_bounded_amount_of_text() {
        let verses: Vec<String> = (1..=176).map(|v| format!("Blessed are the undefiled in the way, who walk in the law of the LORD, verse {v}.")).collect();
        let t = PageText::from_verses(verses.iter().enumerate().map(|(i, s)| (i as u16 + 1, s.as_str())), true);
        let st = style(40.0);
        let (w, h) = (1600.0, 400.0);
        let m = Counting { inner: MonoMeasurer, bytes: std::cell::Cell::new(0) };
        let pages = paginate(&m, &t, &st, w, h);
        let shaped = m.bytes.get();
        assert!(pages.len() > 10, "{}", pages.len());
        let joined: Vec<&str> = pages.iter().flat_map(|r| t.text[r.clone()].split_ascii_whitespace()).collect();
        assert_eq!(joined, t.text.split_ascii_whitespace().collect::<Vec<_>>(), "every word exactly once, in order");
        for (k, r) in pages.iter().enumerate() {
            let p = t.slice(r.clone());
            assert!(fits(&MonoMeasurer, &p.text, &p.marks, &st, w, h), "page {k} overflows");
        }
        assert!(shaped <= 8 * t.text.len(), "shaped {shaped} bytes to page {} bytes of text", t.text.len());
    }

    /// The fast wrap model is only a guess: a page it gets wrong must be caught and re-split,
    /// never put on air overflowing. This measurer wraps earlier than its word widths suggest.
    #[test]
    fn pages_are_verified_against_the_real_measurer() {
        struct Tight;
        impl Measurer for Tight {
            fn measure(&self, text: &str, marks: &[Range<usize>], style: &Resolved, max_width: f32) -> (f32, f32) {
                // Lines hold 30 % less than the advertised width.
                let wrap_at = if max_width > 1.0e6 { max_width } else { max_width * 0.7 };
                MonoMeasurer.measure(text, marks, style, wrap_at)
            }
            fn lines(&self, text: &str, style: &Resolved, max_width: f32) -> usize {
                MonoMeasurer.lines(text, style, max_width * 0.7)
            }
        }
        let t = PageText::plain(ESTHER_8_9);
        let st = style(40.0);
        let (w, h) = (1600.0, 260.0);
        let pages = paginate(&Tight, &t, &st, w, h);
        assert!(pages.len() >= 2);
        let joined: Vec<&str> = pages.iter().flat_map(|r| t.text[r.clone()].split_ascii_whitespace()).collect();
        assert_eq!(joined, t.text.split_ascii_whitespace().collect::<Vec<_>>());
        for (k, r) in pages.iter().enumerate() {
            assert!(fits(&Tight, &t.text[r.clone()], &[], &st, w, h), "page {k} overflows: {}", &t.text[r.clone()]);
        }
    }

    #[test]
    fn secondary_follows_primary_page_count() {
        let p = PageText::plain(ESTHER_8_9);
        let pages = paginate(&MonoMeasurer, &p, &style(40.0), 1600.0, 260.0);
        let s = PageText::plain("Nígbà náà ni a pe àwọn akọ̀wé ọba ní àkókò náà, ní oṣù kẹta, èyíinì ni oṣù Sifani, ní ọjọ́ kẹtàlélógún rẹ̀; a sì kọ ọ́ gẹ́gẹ́ bí gbogbo ohun tí Mordekai pàṣẹ sí àwọn Júù, àti sí àwọn baálẹ̀, àti àwọn olórí ìgbèríko.");
        let sp = split_like(&p, &pages, &s);
        assert_eq!(sp.len(), pages.len());
        let joined: Vec<&str> = sp.iter().flat_map(|r| s.text[r.clone()].split_ascii_whitespace()).collect();
        assert_eq!(joined, s.text.split_ascii_whitespace().collect::<Vec<_>>());
        for r in &sp {
            assert!(!s.text[r.clone()].trim().is_empty());
        }
    }
}
