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
    /// Opens both and refuses an index made with another model or from other Bible text.
    pub fn open(model: &Path, index: &Path, bible: &rhema_bible::schema::Manifest) -> Result<Self, MeaningError> {
        let index = Index::read(index)?;
        let (model, fingerprint) = Model::load(model)?;
        if index.model != fingerprint {
            return Err(MeaningError::OtherModel);
        }
        for s in &index.sources {
            let same = bible.translations.iter().any(|t| t.code == s.code && t.text_sha256 == s.text_sha256);
            if !same {
                return Err(MeaningError::OtherBible(s.code.clone()));
            }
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
