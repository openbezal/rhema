//! OpenLP's song database, `songs.sqlite`.

use rusqlite::Connection;

use super::super::{Incoming, ReadOptions, SkipReason};

pub fn is_songs(_db: &Connection) -> bool {
    false
}

pub fn read(
    _db: &Connection,
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}
