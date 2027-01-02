//! The song library engine (docs/rewrite/10-songs.md). No UI, no presenting: it turns words into
//! groups and slides, keeps them safe on disk, finds them again, and moves them in and out.
#![forbid(unsafe_code)]

pub mod exchange;
pub mod fold;
pub mod following;
pub mod hymnals;
pub mod model;
pub mod online;
pub mod parse;
pub mod run;
pub mod search;
pub mod singers;
pub mod store;
