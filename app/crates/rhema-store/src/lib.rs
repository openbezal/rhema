//! Operator profile, transcript journal, atomic files, export and import (06-data §1.6–1.8).
//!
//! - [`profile`]: `profile.sqlite3`, revisioned sections, never overwritten when unreadable.
//! - [`journal`]: `journal.sqlite3`, per-final commits, crash recovery, New-session transaction.
//! - [`atomic`]: same-dir temp → fsync → replace writes and bounded strict reads.
//! - [`sanitize`]: suggested filenames (§4.9).
//! - [`documents`]: `rhema.session` / `rhema.preferences` / `rhema.themes` (§4.7).
//! - [`restore`]: staged preference restore and theme import.
//! - [`legacy`]: one-time consented import from the Tauri app.
#![forbid(unsafe_code)]

pub mod atomic;
pub mod clock;
pub mod documents;
pub mod journal;
pub mod legacy;
pub mod profile;
pub mod restore;
pub mod sanitize;
pub mod sections;

pub use atomic::{read_document, write_atomic, write_json_document};
pub use journal::{Journal, JournalWriter};
pub use profile::{OpenOutcome, Profile, Snapshot, WriteAck};
pub use sanitize::sanitize_filename;
pub use sections::Section;
