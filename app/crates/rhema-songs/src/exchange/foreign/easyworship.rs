//! EasyWorship: the 6 and 7 song database (`Songs.db` with `SongWords.db`), 6 and 7 schedules
//! (`.ewsx`) and 2009 and older schedules (`.ews`).

use rusqlite::Connection;

use super::super::{Incoming, ReadOptions, SkipReason};

/// Whether this is `Songs.db`.
pub fn is_songs(_db: &Connection) -> bool {
    false
}

/// Whether this is `SongWords.db`.
pub fn is_words(_db: &Connection) -> bool {
    false
}

/// `Songs.db`, with `SongWords.db` when it was found.
pub fn read_database(
    _songs: &Connection,
    _words: Option<&Connection>,
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}

/// Whether a zip with these files is an `.ewsx` schedule.
pub fn is_schedule_zip(_names: &[String]) -> bool {
    false
}

pub fn read_schedule_zip(
    _bytes: &[u8],
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}

/// Whether this is an `.ews` schedule.
pub fn is_old_schedule(_bytes: &[u8]) -> bool {
    false
}

pub fn read_old_schedule(
    _bytes: &[u8],
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}
