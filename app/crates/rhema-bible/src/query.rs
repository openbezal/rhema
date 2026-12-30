//! Turning free text into safe FTS5 `MATCH` expressions (DATA-20, DATA-21, DATA-23).
//!
//! Nothing here ever lets input reach `MATCH` unquoted: every token is wrapped in double quotes
//! (with embedded quotes doubled), so FTS5 operators such as `NEAR`, `OR`, `*`, `-`, `:` and `^`
//! are always literal text. These builders are pure and public so detection can reuse them.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The fixed transcript-search stop-word list (06-data §4.5). It deliberately keeps negations,
/// quantifiers, question words, modals and scripture adverbs (DATA-23).
pub const STOP_WORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "in", "on", "at", "to", "for", "of", "with", "by", "from",
    "is", "it", "be", "are", "was", "were", "been", "has", "have", "had", "do", "does", "did", "that",
    "this", "these", "those", "he", "she", "we", "they", "you", "i", "me", "him", "her", "us", "them",
    "my", "his", "its", "our", "your", "their", "so", "if", "as", "am", "about", "into", "than",
    "just", "also", "very", "like", "even",
];

/// Maximum tokens in the transcript AND tier (DATA-21).
pub const AND_MAX_TOKENS: usize = 12;
/// Maximum tokens in the transcript OR tier (DATA-21).
pub const OR_MAX_TOKENS: usize = 10;

pub fn is_stop_word(word: &str) -> bool {
    let lower = word.to_lowercase();
    STOP_WORDS.contains(&lower.as_str())
}

/// One FTS5 string literal: `"tok"` with `"` doubled.
pub fn quote(token: &str) -> String {
    format!("\"{}\"", token.replace('"', "\"\""))
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

/// NFC-normalises `input` and splits it into words: maximal runs of letters, digits and combining
/// marks. Everything else (punctuation, quotes, apostrophes, `*`, `-`, `:` …) separates words, which
/// matches how the `unicode61` tokenizer splits stored text.
pub fn words(input: &str) -> Vec<String> {
    let nfc: String = input.nfc().collect();
    nfc.split(|c: char| !is_word_char(c)).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// The `MATCH` expression for typed search (DATA-20): every word quoted, implicitly ANDed.
/// `None` when the input holds no searchable word.
pub fn typed_match(input: &str) -> Option<String> {
    let w = words(input);
    (!w.is_empty()).then(|| w.iter().map(|t| quote(t)).collect::<Vec<_>>().join(" "))
}

/// The three transcript-search tiers (DATA-21). A tier is `None` when the input leaves it empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptQueries {
    /// Tier 1: the input stripped to letters, digits, spaces and apostrophes, as one quoted phrase.
    pub phrase: Option<String>,
    /// Tier 2: quoted tokens of length ≥ 2 that are not stop words, at most 12, ANDed.
    pub all: Option<String>,
    /// Tier 3: quoted tokens of length ≥ 3 that are not stop words, at most 10, ORed.
    pub any: Option<String>,
}

pub fn transcript_queries(input: &str) -> TranscriptQueries {
    let nfc: String = input.nfc().collect();
    let stripped: String = nfc
        .chars()
        .map(|c| if is_word_char(c) || c == '\'' || c == '\u{2019}' { c } else { ' ' })
        .collect();
    let phrase_text = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    // A phrase made only of apostrophes has no token for FTS to match.
    let phrase = phrase_text.chars().any(is_word_char).then(|| quote(&phrase_text));

    let tokens = words(&nfc);
    let pick = |min_len: usize, max: usize| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for t in &tokens {
            let lower = t.to_lowercase();
            if t.chars().filter(|c| !is_combining_mark(*c)).count() < min_len || is_stop_word(&lower) {
                continue;
            }
            if !out.contains(&lower) {
                out.push(lower);
            }
            if out.len() == max {
                break;
            }
        }
        out
    };
    let all = pick(2, AND_MAX_TOKENS);
    let any = pick(3, OR_MAX_TOKENS);
    let join = |v: Vec<String>, sep: &str| (!v.is_empty()).then(|| v.iter().map(|t| quote(t)).collect::<Vec<_>>().join(sep));
    TranscriptQueries { phrase, all: join(all, " "), any: join(any, " OR ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_input_is_always_quoted() {
        assert_eq!(typed_match("love"), Some(r#""love""#.into()));
        assert_eq!(typed_match(r#""love" NEAR(-x)"#), Some(r#""love" "NEAR" "x""#.into()));
        assert_eq!(typed_match("a*b:c^d OR e"), Some(r#""a" "b" "c" "d" "OR" "e""#.into()));
        assert_eq!(typed_match("  -- * : "), None);
        assert_eq!(typed_match(""), None);
    }

    #[test]
    fn typed_input_is_nfc_normalised() {
        // "Ọlọ́run" written with a decomposed dot-below and acute.
        let decomposed = "O\u{0323}lo\u{0323}\u{0301}run";
        let m = typed_match(decomposed).unwrap();
        let nfc: String = decomposed.nfc().collect();
        assert_eq!(m, quote(&nfc));
    }

    #[test]
    fn stop_words_keep_meaningful_words() {
        // DATA-23 golden cases.
        let q = transcript_queries("thou shalt not kill");
        assert_eq!(q.all.as_deref(), Some(r#""thou" "shalt" "not" "kill""#));
        assert_eq!(q.any.as_deref(), Some(r#""thou" OR "shalt" OR "not" OR "kill""#));

        let q = transcript_queries("all have sinned");
        assert_eq!(q.all.as_deref(), Some(r#""all" "sinned""#));

        let q = transcript_queries("who is my neighbour");
        assert_eq!(q.all.as_deref(), Some(r#""who" "neighbour""#));
        assert_eq!(q.any.as_deref(), Some(r#""who" OR "neighbour""#));

        for w in ["not", "no", "all", "who", "what", "which", "when", "how", "will", "shall", "should", "may",
            "might", "can", "could", "would", "then", "now", "up", "out", "there", "here"] {
            assert!(!is_stop_word(w), "{w} must not be a stop word");
        }
    }

    #[test]
    fn phrase_tier_strips_to_letters_digits_spaces_apostrophes() {
        let q = transcript_queries("For God so loved the world, that he gave… (John 3:16)");
        assert_eq!(q.phrase.as_deref(), Some(r#""For God so loved the world that he gave John 3 16""#));
        let q = transcript_queries("thy neighbour's \"ox\"");
        assert_eq!(q.phrase.as_deref(), Some(r#""thy neighbour's ox""#));
        assert_eq!(transcript_queries("'' ?").phrase, None);
    }

    #[test]
    fn tier_limits() {
        let long = (0..30).map(|i| format!("word{i:02}")).collect::<Vec<_>>().join(" ");
        let q = transcript_queries(&long);
        assert_eq!(q.all.unwrap().matches('"').count(), AND_MAX_TOKENS * 2);
        assert_eq!(q.any.unwrap().matches(" OR ").count(), OR_MAX_TOKENS - 1);
        // Length rules: "go" is in AND (≥ 2) but not OR (≥ 3).
        let q = transcript_queries("go ye");
        assert_eq!(q.all.as_deref(), Some(r#""go" "ye""#));
        assert_eq!(q.any, None);
    }

    #[test]
    fn transcript_input_with_fts_syntax_is_literal() {
        let q = transcript_queries(r#"love" NEAR(-x) OR *"#);
        assert_eq!(q.phrase.as_deref(), Some(r#""love NEAR x OR""#));
        assert_eq!(q.all.as_deref(), Some(r#""love" "near""#));
    }
}
