//! Finds verses by what they mean (DET-62, DET-63, DATA-26). [`Model`] turns a sentence into a list
//! of numbers, [`Index`] holds those numbers for every verse of a few translations, and [`Meaning`]
//! puts the two together after checking that they belong to each other and to the Bible in use.

mod index;
pub mod model;
mod words;

use std::path::{Path, PathBuf};

use rhema_core::PassageRef;

pub use index::{Index, Source};
pub use model::Model;

/// The model's file.
pub const MODEL_FILE: &str = "leaf.bin";
/// The index, beside the Bible database.
pub const INDEX_FILE: &str = "bible-meaning.bin";
/// The translations indexed: different wordings of a verse find it from different retellings.
pub const TRANSLATIONS: [&str; 4] = ["KJV", "NIV", "NLT", "ESV"];

#[derive(Debug, thiserror::Error)]
pub enum MeaningError {
    #[error("{0}: {1}")]
    File(PathBuf, std::io::Error),
    #[error("{0} is not a sentence model this version can read")]
    NotAModel(PathBuf),
    #[error("{0} is not a verse index this version can read")]
    NotAnIndex(PathBuf),
    #[error("the verse index was made with another model")]
    OtherModel,
    #[error("the verse index was made from another {0}")]
    OtherBible(String),
    #[error("the Bible: {0}")]
    Bible(#[from] rhema_bible::BibleError),
    #[error("a verse did not find itself ({0:.3})")]
    SelfCheck(f32),
}

/// A verse and how close it is (1 = the same).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Near {
    pub verse: PassageRef,
    pub cosine: f32,
}

/// The model with an index that fits it.
pub struct Meaning {
    model: Model,
    index: Index,
}

/// A stored verse must find itself this closely (DET-63).
const SELF_CHECK: f32 = 0.98;

impl Meaning {
    /// Opens both and refuses an index made with another model or from other Bible text. A translation
    /// that is not installed is no reason to refuse: the index holds verse numbers, never the text.
    pub fn open(model: &Path, index: &Path, bible: &rhema_bible::schema::Manifest) -> Result<Self, MeaningError> {
        let index = Index::read(index)?;
        let (model, fingerprint) = Model::load(model)?;
        if index.model != fingerprint {
            return Err(MeaningError::OtherModel);
        }
        if let Some(code) = other_bible(&index.sources, bible) {
            return Err(MeaningError::OtherBible(code));
        }
        Ok(Self { model, index })
    }

    /// John 3:16 as stored must come back first when its own text is looked up.
    pub fn check(&self, john_3_16: &str) -> Result<(), MeaningError> {
        let v = self.model.verse(john_3_16);
        let john = PassageRef { book: 43, chapter: 3, verse: 16 };
        match self.index.nearest(&v, 1).first() {
            Some(n) if n.verse == john && n.cosine >= SELF_CHECK => Ok(()),
            n => Err(MeaningError::SelfCheck(n.map_or(0.0, |n| n.cosine))),
        }
    }

    /// The `k` verses closest to what was said, best first.
    pub fn nearest(&self, said: &str, k: usize) -> Vec<Near> {
        self.index.nearest(&self.model.said(said), k)
    }
}

/// The first translation that is here with other text than the index was made from. With none of them
/// here nothing vouches for the index, so the first is named.
fn other_bible(sources: &[Source], bible: &rhema_bible::schema::Manifest) -> Option<String> {
    let mut any = false;
    for s in sources {
        if let Some(t) = bible.translations.iter().find(|t| t.code == s.code) {
            if t.text_sha256 != s.text_sha256 {
                return Some(s.code.clone());
            }
            any = true;
        }
    }
    if any { None } else { sources.first().map(|s| s.code.clone()) }
}

#[cfg(test)]
mod tests {
    use rhema_bible::schema::{Manifest, ManifestTranslation};

    use super::{Source, other_bible};

    fn bible(have: &[(&str, &str)]) -> Manifest {
        let translation = |&(code, text): &(&str, &str)| ManifestTranslation {
            code: code.into(),
            inputs: Default::default(),
            verses: 1,
            text_sha256: text.into(),
        };
        Manifest {
            version: 1,
            tool: String::new(),
            schema_sha256: String::new(),
            spec_sha256: String::new(),
            translations: have.iter().map(translation).collect(),
            cross_references_sha256: None,
        }
    }

    #[test]
    fn a_bible_that_is_not_installed_is_no_reason_to_refuse_the_index() {
        let made_from = [("KJV", "a"), ("NIV", "b")].map(|(c, t)| Source { code: c.into(), text_sha256: t.into() });
        assert_eq!(other_bible(&made_from, &bible(&[("KJV", "a"), ("NIV", "b")])), None);
        assert_eq!(other_bible(&made_from, &bible(&[("KJV", "a"), ("OYCB", "x")])), None);
        assert_eq!(other_bible(&made_from, &bible(&[("KJV", "a"), ("NIV", "changed")])), Some("NIV".into()));
        assert_eq!(other_bible(&made_from, &bible(&[("KJV", "changed")])), Some("KJV".into()));
        assert_eq!(other_bible(&made_from, &bible(&[("OYCB", "x")])), Some("KJV".into()));
    }
}
