//! Spoken commands that are not addresses: "previous verse" (DET-47) and voice translation
//! switching (DET-100 – DET-103).

/// True when the words contain a previous-verse phrase (DET-47).
pub fn is_previous_verse(words: &[String]) -> bool {
    const PHRASES: &[&[&str]] = &[
        &["previous", "verse"],
        &["last", "verse"],
        &["that", "verse", "again"],
        &["back", "to", "that", "verse"],
        &["the", "same", "verse"],
        &["repeat", "that", "verse"],
    ];
    PHRASES.iter().any(|p| contains_seq(words, p))
}

pub(crate) fn contains_seq(words: &[String], seq: &[&str]) -> bool {
    find_seq(words, seq, 0).is_some()
}

fn find_seq(words: &[String], seq: &[&str], from: usize) -> Option<usize> {
    if seq.is_empty() || words.len() < seq.len() {
        return None;
    }
    (from..=words.len() - seq.len())
        .find(|&i| seq.iter().enumerate().all(|(k, s)| words[i + k] == *s))
}

/// One spoken translation name.
#[derive(Clone, Copy, Debug)]
struct Name {
    words: &'static str,
    /// Candidate codes, first installed wins.
    codes: &'static [&'static str],
    /// May switch with no framing (DET-100 full names).
    alone: bool,
    /// An initialism that may switch as the whole utterance (DET-101).
    initialism: bool,
}

const fn n(words: &'static str, codes: &'static [&'static str], alone: bool) -> Name {
    Name {
        words,
        codes,
        alone,
        initialism: false,
    }
}
const fn init(words: &'static str, codes: &'static [&'static str]) -> Name {
    Name {
        words,
        codes,
        alone: false,
        initialism: true,
    }
}

/// Longer names first (DET-102); the matcher also prefers the longest match.
const NAMES: &[Name] = &[
    n("new king james version", &["NKJV"], true),
    n("new king james", &["NKJV"], true),
    init("nkjv", &["NKJV"]),
    n("king james version", &["KJV"], true),
    n("king james", &["KJV"], false),
    init("kjv", &["KJV"]),
    n("new international version", &["NIV"], true),
    n("new international", &["NIV"], false),
    init("niv", &["NIV"]),
    n("english standard version", &["ESV"], true),
    init("esv", &["ESV"]),
    n("new american standard bible", &["NASB"], true),
    n("new american standard", &["NASB"], true),
    init("nasb", &["NASB"]),
    n("new living translation", &["NLT"], true),
    init("nlt", &["NLT"]),
    n("amplified bible", &["AMP"], true),
    n("amplified version", &["AMP"], true),
    n("amplified", &["AMP"], false),
    init("amp", &["AMP"]),
    n("the message bible", &["MSG"], true),
    n("message bible", &["MSG"], true),
    n("the message", &["MSG"], false),
    n("message", &["MSG"], false),
    init("msg", &["MSG"]),
    n("holman christian standard bible", &["HCSB"], true),
    n("holman christian standard", &["HCSB"], true),
    init("hcsb", &["HCSB"]),
    n("christian standard bible", &["CSB"], true),
    n("christian standard", &["CSB"], false),
    init("csb", &["CSB"]),
    n("new revised standard version", &["NRSV"], true),
    n("new revised standard", &["NRSV"], true),
    init("nrsv", &["NRSV"]),
    n("revised standard version", &["RSV"], true),
    n("revised standard", &["RSV"], false),
    init("rsv", &["RSV"]),
    n("new english translation", &["NET"], true),
    init("net", &["NET"]),
    n("good news translation", &["GNT", "GNB"], true),
    n("good news bible", &["GNB", "GNT"], true),
    n("good news", &["GNT", "GNB"], false),
    n("reina valera", &["SPARV", "RVR1960", "RVR"], true),
    n("spanish", &["SPARV", "RVR1960", "RVR"], false),
    n("darby french", &["FREJND"], true),
    n("french", &["FREJND"], false),
    // DATA-31 allows "PorBLivre"; rhema-core's TranslationCode caps codes at 8 characters.
    n("biblia livre", &["PORBLIVRE", "PORBLIV"], true),
    n("portuguese", &["PORBLIVRE", "PORBLIV"], false),
];

/// Framing that must precede a name (DET-100).
const FRAMES: &[&[&str]] = &[
    &["switch", "to"],
    &["change", "to"],
    &["read", "it", "in"],
    &["read", "that", "in"],
    &["read", "in"],
    &["give", "me"],
    &["show", "me"],
    &["can", "i", "have", "it", "in"],
    &["can", "i", "have", "that", "in"],
    &["that", "in"],
];

/// A recognised translation command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationCommand {
    /// The spoken name, for notices ("NASB is not installed").
    pub name: String,
    pub codes: Vec<&'static str>,
}

fn name_at(words: &[String], i: usize) -> Option<(Name, usize)> {
    let mut best: Option<(Name, usize)> = None;
    for nm in NAMES {
        let parts: Vec<&str> = nm.words.split(' ').collect();
        if i + parts.len() <= words.len()
            && parts.iter().enumerate().all(|(k, p)| words[i + k] == *p)
            && best.is_none_or(|(_, l)| parts.len() > l)
        {
            best = Some((*nm, parts.len()));
        }
    }
    best
}

fn command(nm: Name) -> TranslationCommand {
    TranslationCommand {
        name: nm.words.to_uppercase(),
        codes: nm.codes.to_vec(),
    }
}

/// Parse a translation command from a final's words (DET-100 – DET-102).
pub fn translation_command(words: &[String]) -> Option<TranslationCommand> {
    if words.is_empty() {
        return None;
    }
    // A bare initialism switches only as the whole utterance ("NIV.").
    if words.len() == 1
        && let Some((nm, 1)) = name_at(words, 0)
        && nm.initialism
    {
        return Some(command(nm));
    }
    // Framing + [the] + name.
    for frame in FRAMES {
        let mut from = 0;
        while let Some(i) = find_seq(words, frame, from) {
            let mut j = i + frame.len();
            if let Some((nm, _)) = name_at(words, j) {
                return Some(command(nm));
            }
            if words.get(j).is_some_and(|w| w == "the") {
                j += 1;
                if let Some((nm, _)) = name_at(words, j) {
                    return Some(command(nm));
                }
            }
            from = i + 1;
        }
    }
    // "read … in [the] NAME" and "in [the] NAME translation/version/bible".
    for i in 0..words.len() {
        if words[i] != "in" {
            continue;
        }
        let j = if words.get(i + 1).is_some_and(|w| w == "the") {
            i + 2
        } else {
            i + 1
        };
        if let Some((nm, len)) = name_at(words, j) {
            let suffix = words
                .get(j + len)
                .is_some_and(|w| matches!(w.as_str(), "translation" | "version" | "bible"));
            let read_first = words[0] == "read";
            let ends_here = j + len == words.len();
            if suffix || (read_first && ends_here) {
                return Some(command(nm));
            }
        }
    }
    // A full name alone.
    for i in 0..words.len() {
        if let Some((nm, _)) = name_at(words, i)
            && nm.alone
        {
            return Some(command(nm));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::words;

    fn codes(s: &str) -> Option<&'static str> {
        translation_command(&words(s)).map(|c| c.codes[0])
    }

    #[test]
    fn switches() {
        assert_eq!(codes("give me niv"), Some("NIV"));
        assert_eq!(codes("can i have it in amplified"), Some("AMP"));
        assert_eq!(codes("read john 3:16 in niv"), Some("NIV"));
        assert_eq!(codes("show me the message"), Some("MSG"));
        assert_eq!(
            codes("could you show me that verse in the niv translation"),
            Some("NIV")
        );
        assert_eq!(codes("new king james version"), Some("NKJV"));
        assert_eq!(codes("holman christian standard"), Some("HCSB"));
        assert_eq!(codes("new revised standard"), Some("NRSV"));
        assert_eq!(codes("NIV."), Some("NIV"));
    }

    #[test]
    fn bare_words_never_switch() {
        for s in [
            "God sent a message to his people",
            "cast the net",
            "plug in the amp",
            "the good news is",
            "in the message this morning",
            "our spanish service",
            "french toast",
            "genesis 3 verse 16",
            "the weather is nice",
            "tell me about the bible",
        ] {
            assert_eq!(codes(s), None, "{s}");
        }
    }

    #[test]
    fn previous_verse_phrases() {
        assert!(is_previous_verse(&words("can you show me the last verse")));
        assert!(is_previous_verse(&words("go back to that verse")));
        assert!(!is_previous_verse(&words("the verse says")));
    }
}
