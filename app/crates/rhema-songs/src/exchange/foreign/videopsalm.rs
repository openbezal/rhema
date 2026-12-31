//! VideoPsalm songbooks: almost JSON, with names that are not quoted and line breaks inside text.

use super::super::{Incoming, ReadOptions, SkipReason};

/// Whether text starting with `{` is a VideoPsalm songbook.
pub fn is_songbook(_text: &str) -> bool {
    false
}

pub fn read(
    _text: &str,
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}

/// Whether a zip with these files holds a songbook.
pub fn is_zip(_names: &[String]) -> bool {
    false
}

pub fn read_zip(
    _bytes: &[u8],
    _names: &[String],
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}
