//! Printed sections → groups, slides and the sung order (SONG-18, SONG-21, SONG-23).

use std::collections::{HashMap, HashSet};

use super::{GroupKind, Item, ParseOptions, Parsed, ParsedGroup, ParsedSlide, Section};
use crate::fold::fold;

/// Two sections hold the same words when their folded lines and captions agree. Text without any
/// letters is compared as it is.
fn signature(stanzas: &[Vec<Item>]) -> String {
    let mut lines = String::new();
    let mut captions = String::new();
    for item in stanzas.iter().flatten() {
        let (to, text) = match item {
            Item::Line(l, _) => (&mut lines, l),
            Item::Caption(c) => (&mut captions, c),
        };
        let f = fold(text);
        to.push_str(if f.is_empty() { text } else { &f });
        to.push(' ');
    }
    format!("{lines}\0{captions}")
}

/// SONG-21 and SONG-23: N lines a slide, a blank line ends a slide, and a caption belongs to the
/// words above it (or, at the top of a stanza, to the words below).
fn slides(stanzas: Vec<Vec<Item>>, per_slide: usize) -> Vec<ParsedSlide> {
    fn caption(slide: &mut ParsedSlide, text: String) {
        match &mut slide.caption {
            Some(c) => {
                c.push('\n');
                c.push_str(&text);
            }
            None => slide.caption = Some(text),
        }
    }
    let empty = || ParsedSlide {
        lines: Vec::new(),
        caption: None,
        ends_stanza: false,
    };
    let mut out: Vec<ParsedSlide> = Vec::new();
    let mut waiting: Vec<String> = Vec::new();
    for stanza in stanzas {
        let mut words_below = stanza
            .iter()
            .filter(|i| matches!(i, Item::Line(..)))
            .count();
        let mut open = false;
        for item in stanza {
            match item {
                Item::Line(l, _) => {
                    words_below -= 1;
                    if !open || out.last().is_none_or(|s| s.lines.len() >= per_slide) {
                        out.push(empty());
                        open = true;
                    }
                    if let Some(s) = out.last_mut() {
                        s.lines.push(l);
                        for c in waiting.drain(..) {
                            caption(s, c);
                        }
                    }
                }
                Item::Caption(c) => match out.last_mut() {
                    Some(s) if open || words_below == 0 => caption(s, c),
                    _ => waiting.push(c),
                },
            }
        }
        if let Some(s) = out.last_mut() {
            s.ends_stanza = true;
        }
    }
    if !waiting.is_empty() {
        let mut s = empty();
        s.ends_stanza = true;
        for c in waiting {
            caption(&mut s, c);
        }
        out.push(s);
    }
    out
}

/// A free name for a second, different section printed under a name already used: "Chorus 2",
/// "Verse 1b".
fn other_name(name: &str, taken: &HashSet<String>, next: &mut u32) -> String {
    let numbered = name.ends_with(|c: char| c.is_ascii_digit());
    loop {
        *next += 1;
        let n = *next;
        let candidate = match (numbered, u8::try_from(n)) {
            (true, Ok(k @ 2..=26)) => format!("{name}{}", char::from(b'a' + k - 1)),
            (true, _) => format!("{name} ({n})"),
            (false, _) => format!("{name} {n}"),
        };
        if !taken.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
}

pub(super) fn assemble(sections: Vec<Section>, options: &ParseOptions, out: &mut Parsed) {
    let per_slide = usize::from(options.lines_per_slide.clamp(1, 4));
    let mut taken: HashSet<String> = sections.iter().map(|s| s.name.to_lowercase()).collect();
    let mut first: HashMap<String, usize> = HashMap::new();
    let mut same: HashMap<(String, String), usize> = HashMap::new();
    let mut counters: HashMap<String, u32> = HashMap::new();
    let mut plain_verses: Vec<usize> = Vec::new();
    for s in sections {
        let key = s.name.to_lowercase();
        let known = first.get(&key).copied();
        if s.stanzas.is_empty()
            && let Some(i) = known
        {
            out.printed.push(i);
            continue;
        }
        let sig = (key.clone(), signature(&s.stanzas));
        let mut made = slides(s.stanzas, per_slide);
        if let Some(g) = known.and_then(|i| out.groups.get_mut(i))
            && g.slides.is_empty()
        {
            // The heading came first, the words now.
            g.slides = made;
            let i = known.unwrap_or_default();
            same.insert(sig, i);
            out.printed.push(i);
            continue;
        }
        if let Some(&i) = same.get(&sig) {
            out.printed.push(i);
            continue;
        }
        if made.is_empty() && s.kind.is_display() {
            // "[Instrumental]" with nothing under it still has a card to rest on.
            made.push(ParsedSlide {
                lines: Vec::new(),
                caption: None,
                ends_stanza: true,
            });
        }
        let i = out.groups.len();
        let name = if known.is_some() {
            let next = counters.entry(key.clone()).or_insert(1);
            let name = other_name(&s.name, &taken, next);
            taken.insert(name.to_lowercase());
            name
        } else {
            first.insert(key.clone(), i);
            s.name
        };
        if key == "verse" {
            plain_verses.push(i);
        }
        out.groups.push(ParsedGroup {
            name,
            kind: s.kind,
            slides: made,
        });
        same.insert(sig, i);
        out.printed.push(i);
    }
    // Several plain "Verse" headings: the first becomes "Verse 1".
    if let [i, _, ..] = plain_verses.as_slice()
        && !taken.contains("verse 1")
        && let Some(g) = out.groups.get_mut(*i)
    {
        g.name = "Verse 1".into();
    }
    out.order = sung_order(out);
}

/// SONG-18: a hymn with two or more verses and one refrain printed once, right after the first
/// verse, sings the refrain after every verse.
pub(super) fn sung_order(p: &Parsed) -> Vec<usize> {
    let kind = |i: usize| p.groups.get(i).map(|g| g.kind);
    let is_verse = |i: usize| kind(i) == Some(GroupKind::Verse);
    let refrains: Vec<usize> = p
        .printed
        .iter()
        .copied()
        .filter(|&i| matches!(kind(i), Some(GroupKind::Refrain | GroupKind::Chorus)))
        .collect();
    let verses = p.printed.iter().filter(|&&i| is_verse(i)).count();
    let hymn_shaped = p.printed.iter().all(|&i| {
        kind(i).is_some_and(|k| {
            k.is_display()
                || matches!(
                    k,
                    GroupKind::Verse
                        | GroupKind::Refrain
                        | GroupKind::Chorus
                        | GroupKind::Lyrics
                        | GroupKind::Tag
                        | GroupKind::Coda
                        | GroupKind::Ending
                )
        })
    });
    let first_verse = p.printed.iter().position(|&i| is_verse(i));
    let after_first = first_verse.and_then(|v| p.printed.get(v + 1)).copied();
    match refrains.as_slice() {
        [r] if verses >= 2
            && hymn_shaped
            && after_first == Some(*r)
            && p.groups.get(*r).is_some_and(|g| !g.slides.is_empty()) =>
        {
            let mut order = Vec::with_capacity(p.printed.len() + verses);
            for &i in p.printed.iter().filter(|i| *i != r) {
                order.push(i);
                if is_verse(i) {
                    order.push(*r);
                }
            }
            order
        }
        _ => p.printed.clone(),
    }
}
