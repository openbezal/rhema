//! Group headings (SONG-15, SONG-16, SONG-20).

use serde::{Deserialize, Serialize};

use super::cleanup::is_repeat_mark;

/// What a group is, taken from its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Title,
    Intro,
    Verse,
    PreChorus,
    Chorus,
    PostChorus,
    Refrain,
    Bridge,
    Hook,
    Tag,
    Vamp,
    Interlude,
    Instrumental,
    Turnaround,
    Break,
    Coda,
    Ending,
    Outro,
    AdLib,
    Spoken,
    KeyChange,
    Leader,
    Choir,
    Congregation,
    All,
    Response,
    Call,
    Solo,
    /// Text with no heading (SONG-19).
    Lyrics,
    /// A name the operator typed.
    Custom,
}

impl GroupKind {
    /// Shown and presentable, but not sung (SONG-20).
    pub fn is_display(self) -> bool {
        matches!(
            self,
            Self::Title | Self::Intro | Self::Interlude | Self::Instrumental | Self::Outro
        )
    }

    /// The kind a group name stands for.
    pub fn of(name: &str) -> Self {
        label(name).map_or(Self::Custom, |l| l.kind)
    }
}

const LABELS: &[(&str, &str, GroupKind)] = &[
    ("title", "Title", GroupKind::Title),
    ("introduction", "Intro", GroupKind::Intro),
    ("intro", "Intro", GroupKind::Intro),
    ("verse", "Verse", GroupKind::Verse),
    ("pre chorus", "Pre-Chorus", GroupKind::PreChorus),
    ("prechorus", "Pre-Chorus", GroupKind::PreChorus),
    ("chorus", "Chorus", GroupKind::Chorus),
    ("post chorus", "Post-Chorus", GroupKind::PostChorus),
    ("postchorus", "Post-Chorus", GroupKind::PostChorus),
    ("refrain", "Refrain", GroupKind::Refrain),
    ("bridge", "Bridge", GroupKind::Bridge),
    ("hook", "Hook", GroupKind::Hook),
    ("tag", "Tag", GroupKind::Tag),
    ("vamp", "Vamp", GroupKind::Vamp),
    ("interlude", "Interlude", GroupKind::Interlude),
    ("instrumental", "Instrumental", GroupKind::Instrumental),
    ("turnaround", "Turnaround", GroupKind::Turnaround),
    ("turn around", "Turnaround", GroupKind::Turnaround),
    ("break", "Break", GroupKind::Break),
    ("coda", "Coda", GroupKind::Coda),
    ("ending", "Ending", GroupKind::Ending),
    ("outro", "Outro", GroupKind::Outro),
    ("ad lib", "Ad-lib", GroupKind::AdLib),
    ("adlib", "Ad-lib", GroupKind::AdLib),
    ("spoken", "Spoken", GroupKind::Spoken),
    ("key change", "Key change", GroupKind::KeyChange),
    ("leader", "Leader", GroupKind::Leader),
    ("choir", "Choir", GroupKind::Choir),
    ("congregation", "Congregation", GroupKind::Congregation),
    ("all", "All", GroupKind::All),
    ("response", "Response", GroupKind::Response),
    ("call", "Call", GroupKind::Call),
    ("solo", "Solo", GroupKind::Solo),
    ("lyrics", "Lyrics", GroupKind::Lyrics),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Label {
    pub name: String,
    pub kind: GroupKind,
}

/// "Verse 2", "PRE CHORUS", "chorus2", "Verse 1b" → its tidy name.
pub(crate) fn label(s: &str) -> Option<Label> {
    // No label is longer; this also keeps long lyric lines cheap.
    if s.len() > 40 {
        return None;
    }
    let plain = s
        .to_lowercase()
        .replace(['-', '\u{2010}', '\u{2011}', '\u{2013}', '_'], " ");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    for (key, name, kind) in LABELS {
        let Some(tail) = plain.strip_prefix(key) else {
            continue;
        };
        let tail = tail.trim_start_matches([' ', '#', '.']);
        if tail.is_empty() {
            return Some(Label {
                name: (*name).into(),
                kind: *kind,
            });
        }
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let letter = tail.get(digits..).unwrap_or_default();
        let letter_ok = letter.is_empty()
            || (letter.len() == 1 && letter.bytes().all(|b| b.is_ascii_lowercase()));
        if (1..=3).contains(&digits) && letter_ok {
            let n: u32 = tail.get(..digits)?.parse().ok()?;
            return Some(Label {
                name: format!("{name} {n}{letter}"),
                kind: *kind,
            });
        }
    }
    None
}

/// A line that starts a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Heading {
    pub label: Label,
    /// Words after a label prefix (`Chorus: …`), which are lyrics.
    pub rest: Option<String>,
    /// A remark inside the brackets (`[Chorus: Choir]`), which is not.
    pub note: Option<String>,
}

fn plain(label: Label) -> Heading {
    Heading {
        label,
        rest: None,
        note: None,
    }
}

fn with_note(label: Label, repeat: Option<&str>, note: Option<&str>) -> Heading {
    let parts: Vec<&str> = repeat.into_iter().chain(note).collect();
    Heading {
        label,
        rest: None,
        note: (!parts.is_empty()).then(|| parts.join(" ")),
    }
}

/// "Repeat Chorus" → ("Repeat", "Chorus").
fn split_repeat(s: &str) -> (Option<&str>, &str) {
    match after_word(s, "repeat") {
        Some(rest) => (s.get(.."repeat".len()), rest),
        None => (None, s),
    }
}

fn inside(s: &str, open: char, close: char) -> Option<&str> {
    let inner = s.strip_prefix(open)?.strip_suffix(close)?;
    (!inner.contains([open, close])).then(|| inner.trim())
}

fn strip_colon(s: &str) -> &str {
    s.trim_end_matches([':', '\u{ff1a}', ' '])
}

/// `s` without its first word, when that word is `word` in any case.
fn after_word<'a>(s: &'a str, word: &str) -> Option<&'a str> {
    let head = s.get(..word.len())?;
    let tail = s.get(word.len()..)?;
    (head.eq_ignore_ascii_case(word) && tail.starts_with(' ')).then(|| tail.trim_start())
}

/// Recognises a heading line. `extra` holds the song's own group names, which count only in square
/// brackets so that a lyric line can never turn into a group by accident.
pub(crate) fn heading(line: &str, extra: &[String]) -> Option<Heading> {
    let line = line.trim();
    if let Some(inner) = inside(line, '[', ']') {
        let lower = inner.to_lowercase();
        if let Some(name) = extra.iter().find(|e| e.to_lowercase() == lower) {
            return Some(plain(Label {
                name: name.clone(),
                kind: GroupKind::of(name),
            }));
        }
        return bracketed(inner, true);
    }
    if let Some(inner) = inside(line, '(', ')') {
        return bracketed(inner, false);
    }
    if matches!(line.to_lowercase().as_str(), "ref." | "ref:" | "r:") {
        return Some(plain(refrain()));
    }
    let (repeat, bare) = split_repeat(line);
    if let Some(l) = label(strip_colon(bare)) {
        return Some(with_note(l, repeat, None));
    }
    let (left, right) = line.split_once([':', '\u{ff1a}'])?;
    let l = label(left)?;
    let rest = right.trim();
    Some(Heading {
        label: l,
        rest: (!rest.is_empty()).then(|| rest.to_owned()),
        note: None,
    })
}

fn refrain() -> Label {
    Label {
        name: "Refrain".into(),
        kind: GroupKind::Refrain,
    }
}

fn bracketed(inner: &str, square: bool) -> Option<Heading> {
    let (repeat, body) = split_repeat(inner);
    let body = strip_colon(body);
    if matches!(body.to_lowercase().as_str(), "ref" | "ref.") {
        return Some(with_note(refrain(), repeat, None));
    }
    if let Some(l) = label(body) {
        return Some(with_note(l, repeat, None));
    }
    if body.len() > 200 {
        return None;
    }
    // "[Chorus x2]", "[Chorus: Choir]", "[Verse 1 - Leader]"
    let is_mark = |c: char| matches!(c, ':' | ',' | '-' | '\u{2013}' | '|');
    for (at, _) in body
        .char_indices()
        .filter(|(_, c)| is_mark(*c) || matches!(c, ' ' | '('))
    {
        let (left, right) = body.split_at(at);
        let note = right.trim_start_matches(|c| is_mark(c) || c == ' ').trim();
        let named = right.trim_start().starts_with(is_mark);
        if note.is_empty() || !(is_repeat_mark(note, true) || (square && named)) {
            continue;
        }
        if let Some(l) = label(left.trim()) {
            return Some(with_note(l, repeat, Some(note)));
        }
    }
    None
}

/// SONG-27: a lyric line that may have been meant as a heading.
pub(super) fn looks_like_heading(line: &str) -> bool {
    if line.chars().count() > 80 {
        return false;
    }
    let words = line.split_whitespace().count();
    inside(line, '[', ']').is_some_and(|i| i.chars().any(char::is_alphanumeric))
        || (words <= 4 && line.ends_with(':') && line.chars().any(char::is_alphabetic))
        || line
            .split_once(':')
            .is_some_and(|(l, _)| matches!(l.trim().to_lowercase().as_str(), "ref" | "r"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> Option<String> {
        heading(s, &[]).map(|h| h.label.name)
    }

    #[test]
    fn known_forms() {
        for (line, want) in [
            ("[Verse 1]", "Verse 1"),
            ("[Chorus]", "Chorus"),
            ("[Pre-Chorus]", "Pre-Chorus"),
            ("Chorus", "Chorus"),
            ("Verse 2:", "Verse 2"),
            ("BRIDGE", "Bridge"),
            ("(Chorus)", "Chorus"),
            ("prechorus 2", "Pre-Chorus 2"),
            ("Verse 1b", "Verse 1b"),
            ("Ad lib", "Ad-lib"),
            ("Key change", "Key change"),
            ("Ref.", "Refrain"),
            ("Ref:", "Refrain"),
            ("R:", "Refrain"),
            ("[Repeat Chorus]", "Chorus"),
            ("Congregation:", "Congregation"),
        ] {
            assert_eq!(name(line).as_deref(), Some(want), "{line}");
        }
    }

    #[test]
    fn every_known_label_is_recognised_in_every_form() {
        for (_, label, _) in LABELS {
            for line in [
                format!("[{label}]"),
                format!("({label})"),
                format!("{label}:"),
                label.to_uppercase(),
            ] {
                assert_eq!(name(&line).as_deref(), Some(*label), "{line}");
            }
        }
    }

    #[test]
    fn prefix_keeps_the_rest_as_lyrics() {
        let h = heading("Chorus: Morning by morning", &[]).unwrap();
        assert_eq!(h.label.name, "Chorus");
        assert_eq!(h.rest.as_deref(), Some("Morning by morning"));
    }

    #[test]
    fn remarks_in_brackets_are_notes() {
        let h = heading("[Chorus: Choir & Leader]", &[]).unwrap();
        assert_eq!(h.note.as_deref(), Some("Choir & Leader"));
        let h = heading("[Chorus x2]", &[]).unwrap();
        assert_eq!(h.note.as_deref(), Some("x2"));
        assert_eq!(heading("(All: sing with me)", &[]), None);
    }

    #[test]
    fn lyrics_are_not_headings() {
        for line in [
            "Chorus of angels",
            "All my days",
            "Break every chain now",
            "R: we answer",
            "(Oh my soul)",
            "[Something else]",
            "Verse 1 and 2",
        ] {
            assert_eq!(name(line), None, "{line}");
        }
        assert!(looks_like_heading("[Something else]"));
        assert!(looks_like_heading("R: we answer"));
        assert!(looks_like_heading("Men only:"));
        assert!(!looks_like_heading("(Oh my soul)"));
        let own = heading("[something ELSE]", &["Something else".into()]).unwrap();
        assert_eq!(own.label.name, "Something else");
    }
}
