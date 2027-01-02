//! Copyright, licence and author lines (SONG-25): they fill the credit fields and are listed.

/// Credit fields found in the text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoundCredits {
    pub authors: Vec<String>,
    pub singer: Option<String>,
    pub copyright: Option<String>,
    pub ccli_number: Option<String>,
    pub publisher: Option<String>,
    pub public_domain: bool,
}

impl FoundCredits {
    /// The first line of each sort wins; authors add up.
    pub(super) fn add(&mut self, line: CreditLine) {
        match line {
            CreditLine::Copyright(c) => {
                if c.to_lowercase().contains("public domain") {
                    self.public_domain = true;
                } else if self.copyright.is_none() && !c.is_empty() {
                    self.copyright = Some(c);
                }
            }
            CreditLine::CcliSong(n) => self.ccli_number = self.ccli_number.take().or(n),
            CreditLine::Authors(a) => {
                for name in a {
                    if self.authors.len() < 20 && !self.authors.contains(&name) {
                        self.authors.push(name);
                    }
                }
            }
            CreditLine::Singer(s) => self.singer = self.singer.take().or(Some(s)),
            CreditLine::Publisher(p) => self.publisher = self.publisher.take().or(Some(p)),
            CreditLine::PublicDomain => self.public_domain = true,
            CreditLine::Notice => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CreditLine {
    Copyright(String),
    CcliSong(Option<String>),
    Authors(Vec<String>),
    /// Who sings it, who may not have written it.
    Singer(String),
    Publisher(String),
    PublicDomain,
    /// A licence notice with nothing to keep, such as the church's own licence number.
    Notice,
}

/// A line about the song's makers or licence, which nobody sings.
pub(crate) fn is_credit(line: &str) -> bool {
    credit_line(line).is_some()
}

fn after<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let head = line.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| line.get(prefix.len()..).unwrap_or_default())
}

/// "Ada Obi, Femi Cole & J. Musa" → three names; years are left out.
pub fn split_authors(s: &str) -> Vec<String> {
    let s = s.replace(" and ", " & ").replace(" And ", " & ");
    s.split([',', '&', '|', '/', ';'])
        .map(|p| p.trim_matches(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '.' | ':')))
        .filter(|p| p.chars().any(char::is_alphabetic))
        .map(str::to_owned)
        .collect()
}

/// Every word starts like a name. "Written by the hand of God" fails on "the" and "hand".
pub(super) fn is_name_like(s: &str) -> bool {
    let mut letters = false;
    for w in s.split(|c: char| c.is_whitespace() || matches!(c, '|' | '/' | '&' | ',' | ';')) {
        if matches!(
            w,
            "" | "and" | "de" | "van" | "von" | "der" | "da" | "du" | "la" | "of"
        ) {
            continue;
        }
        let first = w.chars().find(|c| c.is_alphanumeric());
        letters |= first.is_some_and(char::is_alphabetic);
        if first.is_some_and(char::is_lowercase) {
            return false;
        }
    }
    letters && s.chars().count() <= 160
}

fn is_copyright(line: &str) -> bool {
    line.starts_with(['\u{a9}', '\u{2117}'])
        || after(line, "(c)")
            .is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_ascii_digit()))
        || after(line, "copyright").is_some_and(|r| !r.starts_with(char::is_alphanumeric))
}

fn copyright_text(line: &str) -> String {
    let mut rest = line;
    loop {
        let cut = rest.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '\u{a9}' | '\u{2117}' | ':' | '-')
        });
        let cut = after(cut, "copyright")
            .or_else(|| after(cut, "(c)"))
            .unwrap_or(cut);
        if cut.len() == rest.len() {
            return rest.trim().to_owned();
        }
        rest = cut;
    }
}

const NOTICES: &[&str] = &[
    "all rights reserved",
    "used by permission",
    "used with permission",
    "for use solely with",
    "international copyright secured",
];

pub(super) fn credit_line(line: &str) -> Option<CreditLine> {
    let line = line.trim();
    let lower = line.to_lowercase();
    if lower.trim_matches(['.', '(', ')', ' ']) == "public domain" {
        return Some(CreditLine::PublicDomain);
    }
    if is_copyright(line) {
        return Some(CreditLine::Copyright(copyright_text(line)));
    }
    if let Some(rest) = after(line, "ccli")
        && !rest.starts_with(char::is_alphanumeric)
    {
        if lower.contains("licen") {
            return Some(CreditLine::Notice);
        }
        let n: String = rest
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        return Some(CreditLine::CcliSong(
            (1..=12).contains(&n.len()).then_some(n),
        ));
    }
    if NOTICES.iter().any(|n| lower.starts_with(n)) {
        return Some(CreditLine::Notice);
    }
    if let Some((key, value)) = line.split_once(':') {
        let value = value.trim();
        match key.trim().to_lowercase().as_str() {
            "author" | "authors" | "writer" | "writers" | "songwriter" | "songwriters"
            | "composer" | "composers" | "written by" | "words" | "music" | "words and music"
            | "words & music" => return Some(CreditLine::Authors(split_authors(value))),
            "singer" | "singers" | "artist" | "artists" | "sung by" if !value.is_empty() => {
                return Some(CreditLine::Singer(value.to_owned()));
            }
            "publisher" | "publishing" if !value.is_empty() => {
                return Some(CreditLine::Publisher(value.to_owned()));
            }
            _ => {}
        }
    }
    for by in [
        "words and music by",
        "words & music by",
        "music and words by",
        "lyrics and music by",
    ] {
        if let Some(r) = after(line, by) {
            return Some(CreditLine::Authors(split_authors(r)));
        }
    }
    // These also begin real lyric lines, so what follows must look like names.
    for by in [
        "words by ",
        "music by ",
        "lyrics by ",
        "written by ",
        "text by ",
        "composed by ",
    ] {
        if let Some(r) = after(line, by)
            && is_name_like(r)
        {
            return Some(CreditLine::Authors(split_authors(r)));
        }
    }
    after(line, "arranged by ")
        .is_some_and(is_name_like)
        .then_some(CreditLine::Notice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credit_lines() {
        use CreditLine::*;
        let names = |n: &[&str]| Some(Authors(n.iter().map(|s| (*s).to_owned()).collect()));
        for (line, want) in [
            (
                "© 2011 Hillside Songs",
                Some(Copyright("2011 Hillside Songs".into())),
            ),
            (
                "Copyright © 2011 Hillside Songs",
                Some(Copyright("2011 Hillside Songs".into())),
            ),
            ("(c) 2011 Hillside", Some(Copyright("2011 Hillside".into()))),
            (
                "CCLI Song # 1234567",
                Some(CcliSong(Some("1234567".into()))),
            ),
            ("CCLI 1234567", Some(CcliSong(Some("1234567".into())))),
            ("CCLI License # 99", Some(Notice)),
            (
                "Words and music by Ada Obi and Femi Cole",
                names(&["Ada Obi", "Femi Cole"]),
            ),
            ("Written by Ada Obi", names(&["Ada Obi"])),
            (
                "Singer: Harbour Choir",
                Some(Singer("Harbour Choir".into())),
            ),
            (
                "Artist: Harbour Choir",
                Some(Singer("Harbour Choir".into())),
            ),
            ("Words: Ada Obi, 1779", names(&["Ada Obi"])),
            ("Public Domain", Some(PublicDomain)),
            ("Publisher: Hillside", Some(Publisher("Hillside".into()))),
            ("Written by the hand that made me", None),
            ("Words fail me", None),
            ("Copyrighted love", None),
        ] {
            assert_eq!(credit_line(line), want, "{line}");
        }
    }
}
