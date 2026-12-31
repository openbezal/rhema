//! Naming the parts of text that has none (SONG-124).

use std::collections::HashMap;

use super::{GroupKind, ParseOptions, Parsed, ParsedGroup, ParsedSlide, parse};
use crate::fold::fold;

/// Parses words found online. When the text has no headings, a block that repeats is named Chorus
/// and the others Verse 1, 2, … in order; a repeated block is kept once and repeated in the order.
pub fn name_parts(text: &str, options: &ParseOptions) -> Parsed {
    let mut p = parse(text, options);
    let [only] = p.groups.as_slice() else {
        return p;
    };
    if only.kind != GroupKind::Lyrics {
        return p;
    }
    let mut blocks: Vec<Vec<ParsedSlide>> = vec![Vec::new()];
    for s in std::mem::take(&mut p.groups)
        .into_iter()
        .flat_map(|g| g.slides)
    {
        let ends = s.ends_stanza;
        if let Some(b) = blocks.last_mut() {
            b.push(s);
        }
        if ends {
            blocks.push(Vec::new());
        }
    }
    blocks.retain(|b| !b.is_empty());
    let key = |b: &[ParsedSlide]| {
        let raw = b
            .iter()
            .flat_map(|s| s.lines.iter().chain(&s.caption))
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let f = fold(&raw);
        if f.is_empty() { raw } else { f }
    };
    let keys: Vec<String> = blocks.iter().map(|b| key(b)).collect();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for k in &keys {
        *count.entry(k).or_default() += 1;
    }
    let (mut verses, mut choruses) = (0, 0);
    let mut at: HashMap<&str, usize> = HashMap::new();
    p.printed.clear();
    for (b, k) in blocks.into_iter().zip(&keys) {
        if let Some(&i) = at.get(k.as_str()) {
            p.printed.push(i);
            continue;
        }
        let (kind, name) = if count.get(k.as_str()).is_some_and(|n| *n > 1) {
            choruses += 1;
            let name = match choruses {
                1 => "Chorus".to_owned(),
                n => format!("Chorus {n}"),
            };
            (GroupKind::Chorus, name)
        } else {
            verses += 1;
            (GroupKind::Verse, format!("Verse {verses}"))
        };
        at.insert(k, p.groups.len());
        p.printed.push(p.groups.len());
        p.groups.push(ParsedGroup {
            name,
            kind,
            slides: b,
        });
    }
    p.order.clone_from(&p.printed);
    p.guessed_names = true;
    p
}

/// Removes `[01:23.45]` time marks, for results that only have timed words.
pub fn plain_from_synced(text: &str) -> String {
    let is_time = |t: &str| {
        t.len() <= 12
            && t.starts_with(|c: char| c.is_ascii_digit())
            && t.chars()
                .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.'))
    };
    super::split_lines(text)
        .map(|line| {
            let mut rest = line.trim_start();
            while let Some((t, tail)) = rest.strip_prefix('[').and_then(|r| r.split_once(']'))
                && is_time(t)
            {
                rest = tail.trim_start();
            }
            rest
        })
        .collect::<Vec<_>>()
        .join("\n")
}
