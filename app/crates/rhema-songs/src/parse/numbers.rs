//! Numbered hymn verses (SONG-17).

use std::collections::HashMap;

use super::heading::{GroupKind, heading};
use super::{ParseOptions, cleanup, credits};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Style {
    /// `1.`, `1)`, `1:`
    Marked,
    /// The number has the line to itself.
    Alone,
    /// `1 Morning breaks`
    Spaced,
}

/// Splits a leading verse number off a line: "2. Morning" → (2, "Morning").
pub(crate) fn leading_number(line: &str) -> Option<(u32, Style, &str)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let n = line.get(..digits)?.parse().ok()?;
    let tail = line.get(digits..)?;
    if let Some(rest) = tail.strip_prefix(['.', ')', ':']) {
        // "1:30 in the morning" and "2.5" are not verse numbers.
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let rest = rest.trim_start();
        let style = if rest.is_empty() {
            Style::Alone
        } else {
            Style::Marked
        };
        return Some((n, style, rest));
    }
    if tail.trim().is_empty() {
        return Some((n, Style::Alone, ""));
    }
    tail.starts_with(' ')
        .then(|| (n, Style::Spaced, tail.trim_start()))
}

/// Line index → (verse number, rest of the line). Empty unless one way of writing the numbers runs
/// 1, 2, … in order; the strictest way that does wins, so a sung "3 days later" after "1." and
/// "2." stays lyrics.
pub(super) fn numbered_verses(
    lines: &[String],
    options: &ParseOptions,
) -> HashMap<usize, (u32, String)> {
    let headings = |l: &String| heading(l, &options.extra_headings);
    let structured = lines
        .iter()
        .find(|l| !l.is_empty())
        .is_some_and(|l| l.starts_with('[') && headings(l).is_some())
        || lines
            .iter()
            .filter_map(headings)
            .any(|h| h.label.kind == GroupKind::Verse);
    if structured {
        return HashMap::new();
    }
    let found: Vec<(usize, u32, Style, &str)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            l.starts_with(|c: char| c.is_ascii_digit())
                && !cleanup::is_repeat_mark(l, false)
                && !cleanup::is_clutter(l)
                && credits::credit_line(l).is_none()
        })
        .filter_map(|(i, l)| leading_number(l).map(|(n, s, rest)| (i, n, s, rest)))
        .collect();
    use Style::{Alone, Marked, Spaced};
    for styles in [
        &[Marked][..],
        &[Alone],
        &[Marked, Alone],
        &[Spaced],
        &[Marked, Alone, Spaced],
    ] {
        let run: Vec<_> = found.iter().filter(|f| styles.contains(&f.2)).collect();
        if run.len() >= 2 && run.iter().zip(1..).all(|(f, want)| f.1 == want) {
            return run
                .into_iter()
                .map(|&(i, n, _, rest)| (i, (n, rest.to_owned())))
                .collect();
        }
    }
    HashMap::new()
}
