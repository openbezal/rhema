//! Domain types, actions, `Core` state and the pure reducer. No I/O, no Rune (ARCH §2–3).

pub mod canon;
pub mod core;
pub mod feeds;
pub mod ident;
pub mod outputs;
pub mod stopwords;

pub use crate::core::*;
pub use feeds::{Card, CardIn, CardKind, Feeds, Millis, ParaphraseLimits, RunId, Score, Segment, Transcript};
pub use ident::{Passage, PassageRef, TranslationCode, VerseRef};
pub use outputs::{DisplayKey, OutputId, OutputKind, OutputSettings, OutputSpec, OutputState, Pages};

#[cfg(test)]
mod tests;
