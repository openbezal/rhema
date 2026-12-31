//! Detection: direct references, context, reading mode, voice commands, paraphrase fusion,
//! Deepgram keyterms and the regression-corpus replay (spec `docs/rewrite/03-detection.md`).
//!
//! The [`Detector`] actor owns all detection state and reads time only through an injectable
//! [`Clock`]. Verse existence and text come only from `rhema_core::VerseLookup`; a reference with
//! no verified text never becomes a card.

#![forbid(unsafe_code)]

pub mod books;
pub mod clock;
pub mod commands;
pub mod cut;
pub mod detector;
pub mod direct;
pub mod keyterms;
pub mod paraphrase;
pub mod parse;
pub mod reading;
pub mod replay;
pub mod testing;
pub mod text;

pub use clock::{Clock, ManualClock, Millis, MonotonicClock};
pub use detector::{
    DEDUP_MS, DetectionEvent, Detector, DirectCard, Emitted, Input, Output, RunId, Settings,
    Transcript,
};
pub use direct::Origin;
pub use keyterms::keyterms;
pub use paraphrase::{
    FtsHit, FtsQuery, FtsTier, ParaphraseCard, ParaphraseJob, PassageSearch, Rarity, Reason, ScoreKind,
    VectorHit,
};
pub use reading::{AdvanceCause, ReadingEvent};

/// Books named in `text` (exact aliases only), for diagnostics and tests (RC-87).
pub fn books_mentioned(text: &str) -> Vec<u8> {
    books::find_exact(&text::tokenize(text))
        .iter()
        .map(|b| b.book)
        .collect()
}
