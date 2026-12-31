//! Reading a translation from its JSON file: `{"books": [{"name", "chapters": [{"chapter",
//! "verses": [{"verse", "text"}]}]}]}`. What comes out is validated against the spec afterwards.

use std::path::Path;

use rhema_bible::schema::OSIS;
use rhema_core::canon;
use serde::Deserialize;

use crate::spec::TranslationSpec;
use crate::{BuildError, sha256_hex};

/// A translation before validation. Coordinates stay wide (`i64`) so validation, not a conversion,
/// rejects out-of-range values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTranslation {
    pub books: Vec<SourceBook>,
    pub verses: Vec<SourceVerse>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceBook {
    pub number: i64,
    pub name: String,
    pub abbreviation: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceVerse {
    pub book: i64,
    pub chapter: i64,
    pub verse: i64,
    pub text: String,
}

#[derive(Deserialize)]
struct File {
    books: Vec<Book>,
}

#[derive(Deserialize)]
struct Book {
    name: String,
    chapters: Vec<Chapter>,
}

#[derive(Deserialize)]
struct Chapter {
    chapter: i64,
    verses: Vec<Verse>,
}

#[derive(Deserialize)]
struct Verse {
    verse: i64,
    text: String,
}

/// The canonical number of a book by its English name, also with Roman numerals ("II Samuel").
/// Its position in the file is never used (DATA-03).
fn book_number(name: &str) -> Option<u8> {
    let name = name.trim();
    let arabic = [("III ", "3 "), ("II ", "2 "), ("I ", "1 ")]
        .iter()
        .find_map(|(roman, n)| name.strip_prefix(roman).map(|rest| format!("{n}{rest}")));
    let name = match arabic.as_deref().unwrap_or(name) {
        "Revelation of John" => "Revelation",
        "Song of Songs" | "Canticles" => "Song of Solomon",
        "Psalm" => "Psalms",
        n => n,
    };
    canon::BOOKS.iter().find(|b| b.english == name).map(|b| b.number)
}

/// Single spaces, and none at the ends.
fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reads the file `spec` names in `dir`. A file other than the pinned one is refused (DATA-02).
pub fn load(dir: &Path, spec: &TranslationSpec) -> Result<SourceTranslation, BuildError> {
    let path = dir.join(&spec.file);
    let input = |e: &dyn std::fmt::Display| BuildError::Input(format!("{}: {}: {e}", spec.code, path.display()));
    let bytes = std::fs::read(&path).map_err(|e| input(&e))?;
    let actual = sha256_hex(&bytes);
    if !spec.sha256.eq_ignore_ascii_case(&actual) {
        return Err(BuildError::HashMismatch { file: path.display().to_string(), expected: spec.sha256.clone(), actual });
    }
    let file: File = serde_json::from_slice(&bytes).map_err(|e| input(&e))?;
    let mut out = SourceTranslation { books: Vec::new(), verses: Vec::new() };
    for b in file.books {
        let number = book_number(&b.name).ok_or_else(|| input(&format_args!("unknown book {:?}", b.name)))?;
        let abbreviation = OSIS[usize::from(number) - 1].to_owned();
        let book = i64::from(number);
        for c in b.chapters {
            out.verses.extend(c.verses.into_iter().map(|v| SourceVerse {
                book,
                chapter: c.chapter,
                verse: v.verse,
                text: if spec.tidy { tidy(&v.text) } else { v.text },
            }));
        }
        out.books.push(SourceBook { number: book, name: b.name, abbreviation });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_are_known_by_name() {
        for b in canon::BOOKS.iter() {
            assert_eq!(book_number(b.english), Some(b.number));
        }
        assert_eq!((book_number("I Samuel"), book_number("II Kings"), book_number("III John")), (Some(9), Some(12), Some(64)));
        assert_eq!((book_number("Isaiah"), book_number("Revelation of John"), book_number("Song of Songs")), (Some(23), Some(66), Some(22)));
        assert_eq!((book_number("Tobit"), book_number("IV Kings")), (None, None));
    }

    #[test]
    fn tidying_only_touches_spaces() {
        assert_eq!(tidy(" vida  eterna. \n"), "vida eterna.");
        assert_eq!(tidy(" "), "");
    }
}
