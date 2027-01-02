//! The one stop-word list for searching the Bible by what was said (06-data §4.5, DATA-23, DET-61),
//! shared by the detector and the Bible search so both drop the same words.
//!
//! It never holds negations, "all", question words, modals or scripture adverbs: "thou shalt not
//! kill" and "all have sinned" depend on them.

/// Lowercase, in no particular order.
pub const STOP_WORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "in", "on", "at", "to", "for", "of", "with", "by", "from",
    "is", "it", "be", "are", "was", "were", "been", "has", "have", "had", "do", "does", "did", "that",
    "this", "these", "those", "he", "she", "we", "they", "you", "i", "me", "him", "her", "us", "them",
    "my", "his", "its", "our", "your", "their", "so", "if", "as", "am", "about", "into", "over", "than",
    "just", "also", "very", "like", "even",
    // Speech filler that is never what a verse is found by.
    "um", "uh", "okay", "yeah", "going", "gonna", "really", "today", "morning", "get", "got", "let", "let's",
];

/// Whether `word` (any case) is on the list.
pub fn is_stop_word(word: &str) -> bool {
    STOP_WORDS.iter().any(|s| s.eq_ignore_ascii_case(word))
}
