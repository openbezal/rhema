//! EasyWorship 2009 and older: `.ews` schedules. Numbers are little-endian and text is
//! Windows-1252. The layout is described at github.com/meinders/lithium-ews.

use std::io::Read;

use flate2::read::ZlibDecoder;

use super::super::super::text::decode_windows;
use super::super::super::{Incoming, MAX_BUNDLE, ReadOptions, SkipReason};
use super::super::{Draft, MAX_SONGS, MAX_WORDS};
use super::{add, ccli, damaged, part};
use crate::parse::split_authors;

const OLD_SCHEDULE: &[u8] = b"EasyWorship Schedule File Version";

/// Whether this is an `.ews` schedule, or the 2009 database, which gets a reason of its own.
pub fn is_old_schedule(bytes: &[u8]) -> bool {
    bytes.starts_with(OLD_SCHEDULE) || is_paradox(bytes)
}

/// `Songs.DB` or `Songs.MB` of EasyWorship 2009 and older.
fn is_paradox(bytes: &[u8]) -> bool {
    let header = bytes.get(..2048).unwrap_or(bytes);
    let has = |name: &[u8]| header.windows(name.len()).any(|w| w == name);
    let titles = header.get(2..4) == Some(&[0, 8]) && has(b"Title\0") && has(b"Words\0");
    let words =
        header.starts_with(&[0, 1, 0]) && header.get(5..9) == Some(&[0x82, 0x73, 0x02, 0x00]);
    titles || words
}

pub fn read_old_schedule(
    bytes: &[u8],
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    if is_paradox(bytes) {
        return Err(SkipReason::Unreadable(
            "it is the song database of EasyWorship 2009 or older. Put the songs in a schedule \
             there, save it and choose that file"
                .into(),
        ));
    }
    let cut = || SkipReason::Unreadable("the schedule is cut short".into());
    let start = match bytes.get(35..38).ok_or_else(cut)? {
        b"  5" => 56,
        b"  3" => 48,
        b"1.6" => 40,
        _ => {
            return Err(SkipReason::Unreadable(
                "it is from a version of EasyWorship that Rhema does not know".into(),
            ));
        }
    };
    let count = int32(bytes, start).ok_or_else(cut)?;
    let length = bytes
        .get(start + 4..start + 6)
        .and_then(|b| b.try_into().ok())
        .map(|b| usize::from(u16::from_le_bytes(b)))
        .ok_or_else(cut)?;
    // Up to and with the content type.
    if length < 824 {
        return Err(SkipReason::Unreadable("its list is damaged".into()));
    }
    let entries = bytes.get(start + 6..).unwrap_or_default();
    let mut any = false;
    let mut room = MAX_BUNDLE;
    for (i, entry) in entries.chunks_exact(length).take(count).enumerate() {
        if i >= MAX_SONGS {
            return Err(SkipReason::TooLarge);
        }
        if int32(entry, 820) != Some(1) {
            continue;
        }
        any = true;
        let song = Draft {
            title: fixed(entry, 0, 50),
            authors: split_authors(&fixed(entry, 307, 50)),
            copyright: Some(fixed(entry, 358, 100)),
            publisher: Some(fixed(entry, 459, 50)),
            // Version 1.6 entries end before it.
            ccli_number: ccli(&fixed(entry, 1410, 10)),
            ..Draft::default()
        };
        let parts = int32(entry, 800)
            .ok_or_else(damaged)
            .and_then(|at| inflate(bytes, at, &mut room))
            .and_then(|t| Ok(vec![part(&t)?]));
        add(song, parts, name, options, out);
    }
    if entries.len() / length < count {
        return Err(cut());
    }
    if any {
        Ok(())
    } else {
        Err(SkipReason::NoWords)
    }
}

/// The compressed words at `at`. `room` is what all songs together may still unpack to, because
/// any number of entries can point at the same place.
pub(super) fn inflate(bytes: &[u8], at: usize, room: &mut usize) -> Result<Vec<u8>, SkipReason> {
    let packed = || {
        let length = int32(bytes, at)?.checked_sub(10)?;
        let from = at.checked_add(4)?;
        bytes.get(from..from.checked_add(length)?)
    };
    let mut words = Vec::new();
    let read = ZlibDecoder::new(packed().ok_or_else(damaged)?)
        .take(MAX_WORDS.min(*room) as u64 + 1)
        .read_to_end(&mut words);
    if words.len() > MAX_WORDS.min(*room) {
        return Err(SkipReason::TooLarge);
    }
    *room -= words.len();
    read.map_err(|_| damaged())?;
    Ok(words)
}

/// A number that is a size, a count or a place, so never negative.
fn int32(bytes: &[u8], at: usize) -> Option<usize> {
    let b = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(i32::from_le_bytes(b)).ok()
}

/// Text of at most `length` bytes, ended early by a NUL.
fn fixed(entry: &[u8], at: usize, length: usize) -> String {
    let b = entry.get(at..at + length).unwrap_or_default();
    let end = b.iter().position(|b| *b == 0).unwrap_or(b.len());
    decode_windows(b.get(..end).unwrap_or_default(), 1252)
}
