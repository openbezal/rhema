//! Deepgram keyterm list (DET-120, known bug 4). Priority: the 66 books → spoken numbered-book
//! forms ("First Corinthians") → "chapter", "verse" → everything else. Number words are never sent:
//! `numerals=true` already converts them.

use rhema_core::canon;

/// Deepgram's keyterm cap.
pub const DEEPGRAM_CAP: usize = 100;

/// The rest, after books and keywords, most useful first.
const REST: &[&str] = &[
    "verses",
    "Psalm",
    "Song of Songs",
    "gospel",
    "epistle",
    "scripture",
    "Jesus",
    "Christ",
    "Lord",
    "God",
    "Holy Spirit",
    "the Bible says",
    "it is written",
    "turn to",
    "reading from",
    "next verse",
    "previous verse",
    "next chapter",
    "our text",
];

const ORDINALS: [&str; 3] = ["First", "Second", "Third"];

/// Build the keyterm list, deduplicated (case-insensitive) and capped at `cap`.
pub fn keyterms(cap: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |s: String, out: &mut Vec<String>| {
        if out.len() < cap && !out.iter().any(|o| o.eq_ignore_ascii_case(&s)) {
            out.push(s);
        }
    };
    for b in &canon::BOOKS {
        push(b.english.to_owned(), &mut out);
    }
    for b in &canon::BOOKS {
        let mut parts = b.english.splitn(2, ' ');
        if let (Some(n @ ("1" | "2" | "3")), Some(base)) = (parts.next(), parts.next()) {
            let i = usize::from(n.as_bytes()[0] - b'1');
            push(format!("{} {base}", ORDINALS[i]), &mut out);
        }
    }
    push("chapter".to_owned(), &mut out);
    push("verse".to_owned(), &mut out);
    for r in REST {
        push((*r).to_owned(), &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{tens_word, unit_word};

    #[test]
    fn books_and_spoken_forms_fit_before_the_cap() {
        let k = keyterms(DEEPGRAM_CAP);
        assert!(k.len() <= DEEPGRAM_CAP);
        for b in &canon::BOOKS {
            assert!(k.iter().any(|t| t == b.english), "{} missing", b.english);
        }
        assert_eq!(
            &k[..66].iter().map(String::as_str).collect::<Vec<_>>()[..2],
            &["Genesis", "Exodus"]
        );
        for t in [
            "First Corinthians",
            "Second Kings",
            "Third John",
            "First Samuel",
            "chapter",
            "verse",
        ] {
            assert!(k.iter().any(|x| x == t), "{t} missing");
        }
        let pos = |t: &str| k.iter().position(|x| x == t).unwrap();
        assert!(pos("Revelation") < pos("First Samuel"));
        assert!(pos("Third John") < pos("chapter"));
        assert!(pos("verse") < pos("Jesus"));
    }

    #[test]
    fn no_number_words() {
        for t in keyterms(DEEPGRAM_CAP) {
            for w in t.split(' ') {
                let w = w.to_lowercase();
                assert!(
                    unit_word(&w).is_none() && tens_word(&w).is_none() && w != "hundred",
                    "{t}"
                );
            }
        }
    }

    #[test]
    fn small_caps_keep_books_first() {
        let k = keyterms(70);
        assert_eq!(k.len(), 70);
        assert_eq!(k[65], "Revelation");
        assert_eq!(k[66], "First Samuel");
    }
}
