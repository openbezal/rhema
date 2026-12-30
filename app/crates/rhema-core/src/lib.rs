//! Domain types, actions, `Core` state and the pure reducer. No I/O, no Rune (ARCH §2–3).

pub mod canon;
pub mod core;
pub mod ident;

pub use crate::core::*;
pub use ident::{Passage, PassageRef, TranslationCode, VerseRef};

#[cfg(test)]
mod tests;
