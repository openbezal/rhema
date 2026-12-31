//! ProPresenter: `.pro4`, `.pro5` and `.pro6` (XML), 7 and later `.pro` (protocol buffers), and the
//! zips `.pro6x` and `.probundle`.

use super::super::{Incoming, ReadOptions, SkipReason};

/// Whether XML is a ProPresenter 4 to 6 document.
pub fn is_xml(_xml: &str) -> bool {
    false
}

pub fn read_xml(
    _xml: &str,
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}

/// Whether bytes that are not text are a ProPresenter 7 document.
pub fn is_seven(_bytes: &[u8]) -> bool {
    false
}

pub fn read_seven(
    _bytes: &[u8],
    _name: &str,
    _options: &ReadOptions,
    _out: &mut Incoming,
) -> Result<(), SkipReason> {
    Err(SkipReason::UnknownFormat)
}

/// Whether a zip with these files holds ProPresenter documents.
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
