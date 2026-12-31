//! What the parser takes out of pasted text (SONG-24). Everything found here is listed for the
//! operator, never dropped silently (SONG-28).

/// `(x2)`, `[Repeat]`, `x3`, `2x`, `Repeat x2`. "Repeat after me" is not one.
pub(super) fn is_repeat_mark(s: &str, in_brackets: bool) -> bool {
    let s = s.trim();
    for (o, c) in [('(', ')'), ('[', ']')] {
        if let Some(inner) = s.strip_prefix(o).and_then(|r| r.strip_suffix(c)) {
            return !inner.contains(['(', ')', '[', ']']) && is_repeat_mark(inner, true);
        }
    }
    if s.len() > 24 {
        return false;
    }
    let lower = s.to_lowercase().replace('\u{d7}', "x");
    let mut words: Vec<&str> = lower
        .split_whitespace()
        .map(|w| w.trim_matches(['.', ':', ',']))
        .collect();
    let repeat = words.first() == Some(&"repeat");
    if repeat {
        words.remove(0);
    }
    let number = |w: &str| (1..=2).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit());
    let times = |w: &str| {
        w.strip_prefix('x').is_some_and(number) || w.strip_suffix('x').is_some_and(number)
    };
    match words.as_slice() {
        [] => repeat,
        [w] => times(w) || (repeat && (number(w) || *w == "twice")),
        ["x", n] | [n, "x"] => number(n),
        [n, "times"] => number(n) && (repeat || in_brackets),
        _ => false,
    }
}

/// Splits a repeat mark off the end of a sung line. A bare "repeat" stays: it is sung.
pub(super) fn split_trailing_repeat(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_end();
    for (o, c) in [('(', ')'), ('[', ']')] {
        if line.ends_with(c)
            && let Some(at) = line.rfind(o)
        {
            let (head, tail) = line.split_at(at);
            return (is_repeat_mark(tail, true) && !head.trim().is_empty())
                .then(|| (head.trim_end(), tail));
        }
    }
    let at = line.rfind(' ')?;
    let (head, tail) = line.split_at(at);
    let tail = tail.trim();
    (tail.chars().any(|c| c.is_ascii_digit()) && is_repeat_mark(tail, false))
        .then(|| (head.trim_end(), tail))
}

/// Splits a lyric site's "Embed" marker off the last line ("…going home15Embed").
pub(super) fn split_embed(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_end();
    let head = line.strip_suffix("Embed")?;
    let head = head.trim_end_matches(|c: char| c.is_ascii_digit());
    Some((head.trim_end(), line.get(head.len()..)?.trim()))
}

fn root(s: &str) -> Option<&str> {
    let rest = s.strip_prefix(|c: char| ('A'..='G').contains(&c))?;
    Some(
        rest.strip_prefix(['#', 'b', '\u{266f}', '\u{266d}'])
            .unwrap_or(rest),
    )
}

const CHORD_PARTS: &[&str] = &[
    "maj", "min", "dim", "aug", "sus", "add", "m", "M", "\u{b0}", "\u{f8}", "\u{394}", "+", "-",
    "(", ")", "#", "b", "\u{266f}", "\u{266d}",
];

fn is_chord(token: &str) -> bool {
    let Some(mut rest) = root(token) else {
        return false;
    };
    loop {
        if rest.is_empty() {
            return true;
        }
        if let Some(bass) = rest.strip_prefix('/')
            && root(bass) == Some("")
        {
            return true;
        }
        if let Some(r) = CHORD_PARTS.iter().find_map(|p| rest.strip_prefix(p)) {
            rest = r;
        } else if let Some(r) = rest.strip_prefix(|c: char| c.is_ascii_digit()) {
            rest = r;
        } else {
            return false;
        }
    }
}

/// `G  D/F#  Em  C`, with bar lines and brackets allowed.
pub(super) fn is_chord_line(line: &str) -> bool {
    let mut chords = 0;
    for t in line.split(|c: char| c.is_whitespace() || matches!(c, '|' | '[' | ']' | ',')) {
        let t = t
            .strip_prefix('(')
            .and_then(|x| x.strip_suffix(')'))
            .unwrap_or(t);
        if t.is_empty() || matches!(t, "-" | "\u{2013}" | "/" | "%" | "." | ":" | "N.C." | "NC") {
            continue;
        }
        if is_chord(t) {
            chords += 1;
        } else if !is_repeat_mark(t, false) {
            return false;
        }
    }
    chords > 0
}

pub(super) fn is_number_only(line: &str) -> bool {
    let t = line.trim_matches(|c: char| !c.is_alphanumeric());
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

/// Lines that carry neither words nor digits, such as `-----`.
pub(super) fn is_ornament(line: &str) -> bool {
    !line.chars().any(char::is_alphanumeric)
}

const SITE_LINES: &[&str] = &[
    "genius",
    "genius lyrics",
    "azlyrics",
    "musixmatch",
    "lyricfind",
    "hymnary",
    "songselect",
    "songselect by ccli",
    "ultimate guitar",
    "worship together",
    "share",
    "print",
    "tweet",
    "email",
    "copy",
    "copy link",
    "share this",
    "share this song",
    "share lyrics",
    "share on facebook",
    "share on twitter",
    "share on whatsapp",
    "share on x",
    "print lyrics",
    "print this page",
    "print this song",
    "download pdf",
    "advertisement",
    "advertisements",
    "submit corrections",
    "report a problem",
    "add to favorites",
    "add to favourites",
    "sign up",
    "log in",
    "sign in",
];

/// Web-page clutter that takes a whole line.
pub(super) fn is_clutter(line: &str) -> bool {
    let lower = line.to_lowercase();
    let t = lower.trim_matches(|c: char| !c.is_alphanumeric());
    if SITE_LINES.contains(&t) {
        return true;
    }
    let after_count = t.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, ',' | '.'));
    if after_count.len() < t.len() && after_count.trim_start().starts_with("contributor") {
        return true;
    }
    if t.starts_with("see ") && t.contains("get tickets as low as") {
        return true;
    }
    lower.split_whitespace().any(is_address)
}

fn is_address(word: &str) -> bool {
    if word.contains("://") || word.starts_with("www.") {
        return true;
    }
    [".com", ".org", ".net", ".co.uk"].iter().any(|tld| {
        word.split_once(tld).is_some_and(|(host, rest)| {
            host.chars().next_back().is_some_and(char::is_alphanumeric)
                && !rest.starts_with(char::is_alphanumeric)
        })
    })
}

/// "You might also like", which lyric sites glue to the front of the next line.
pub(super) fn split_suggestion(line: &str) -> Option<(&str, &str)> {
    const MARK: &str = "you might also like";
    let head = line.get(..MARK.len())?;
    head.eq_ignore_ascii_case(MARK)
        .then(|| (head, line.get(MARK.len()..).unwrap_or_default().trim()))
}

const METADATA_KEYS: &[&str] = &[
    "album",
    "key",
    "original key",
    "capo",
    "tempo",
    "bpm",
    "artist",
    "genre",
    "time signature",
    "release date",
    "released",
    "year",
    "duration",
    "tuning",
    "track",
];

/// `Album:`, `Key:`, `Capo 2`, `Tempo:` …
pub(super) fn is_metadata(line: &str) -> bool {
    let lower = line.to_lowercase();
    if let Some((k, _)) = lower.split_once(':')
        && METADATA_KEYS.contains(&k.trim())
    {
        return true;
    }
    lower
        .strip_prefix("capo ")
        .is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_ascii_digit()))
}

/// The song name in a first line such as "12 ContributorsHill of Mercy Lyrics".
pub(super) fn title_from_lyrics_line(line: &str) -> Option<String> {
    if line.chars().count() >= 90 {
        return None;
    }
    let cut = line.len().checked_sub("lyrics".len())?;
    if !line.get(cut..)?.eq_ignore_ascii_case("lyrics") {
        return None;
    }
    let head = line.get(..cut)?;
    let head = match head.split_once("Contributors") {
        Some((n, t)) if n.trim().bytes().all(|b| b.is_ascii_digit()) => t,
        _ => head,
    };
    let head =
        head.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '\u{2013}' | ':' | '|'));
    (!head.is_empty()).then(|| head.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_marks() {
        for s in [
            "(x2)",
            "[Repeat]",
            "x3",
            "X3",
            "2x",
            "(2x)",
            "Repeat",
            "repeat x2",
            "(3 times)",
            "×2",
            "x 4",
        ] {
            assert!(is_repeat_mark(s, false), "{s}");
        }
        for s in [
            "Repeat the sounding",
            "3 times",
            "x",
            "xylophone",
            "times 3",
            "",
        ] {
            assert!(!is_repeat_mark(s, false), "{s}");
        }
        assert_eq!(
            split_trailing_repeat("Sing it loud (x2)"),
            Some(("Sing it loud", "(x2)"))
        );
        assert_eq!(
            split_trailing_repeat("Sing it loud x3"),
            Some(("Sing it loud", "x3"))
        );
        assert_eq!(split_trailing_repeat("And again we repeat"), None);
        assert_eq!(split_trailing_repeat("Holy (forever)"), None);
    }

    #[test]
    fn chords() {
        for s in [
            "G  D/F#  Em  C",
            "Am7 | Dsus4 | Gmaj7",
            "[G] [C]",
            "Bb F/A Gm7 x2",
            "(E) A",
            "N.C. G",
        ] {
            assert!(is_chord_line(s), "{s}");
        }
        for s in [
            "A new day",
            "Go",
            "Be still",
            "Add to me",
            "Em I",
            "",
            "|",
            "x2",
            "Dad",
        ] {
            assert!(!is_chord_line(s), "{s}");
        }
    }

    #[test]
    fn clutter() {
        for s in [
            "See us at https://example.org/x",
            "www.example.net",
            "12 Contributors",
            "Print",
            "lyrics at example.com",
        ] {
            assert!(is_clutter(s), "{s}");
        }
        for s in [
            "Share the good news",
            "Print it on my heart",
            "Come. Compel them",
            "12 disciples",
        ] {
            assert!(!is_clutter(s), "{s}");
        }
    }

    #[test]
    fn embed_and_titles() {
        assert_eq!(
            split_embed("we are home15Embed"),
            Some(("we are home", "15Embed"))
        );
        assert_eq!(split_embed("Embed"), Some(("", "Embed")));
        assert_eq!(split_embed("Embedded"), None);
        assert_eq!(
            title_from_lyrics_line("12 ContributorsHill of Mercy Lyrics").as_deref(),
            Some("Hill of Mercy")
        );
        assert_eq!(title_from_lyrics_line("Hill of Mercy"), None);
    }

    #[test]
    fn metadata() {
        assert!(is_metadata("Key: G"));
        assert!(is_metadata("Capo 2"));
        assert!(!is_metadata("Key to my heart"));
    }
}
