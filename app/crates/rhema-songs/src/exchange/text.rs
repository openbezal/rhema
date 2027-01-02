//! Plain-text songs: one per file (SONG-107).

use super::{IncomingSong, ReadOptions, SkipReason};
use crate::model::{Rights, Song};
use crate::parse::heading::heading;
use crate::parse::{ParseOptions, normalise, parse, split_lines};

/// Windows-1252 0x80–0x9F, which old Windows song files use for quotes and dashes.
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Bytes in the code page a Rich Text file names.
pub(super) fn decode_windows(bytes: &[u8], code_page: u32) -> String {
    let label = match code_page {
        65001 => "utf-8".to_owned(),
        10000 => "macintosh".to_owned(),
        932 => "shift_jis".to_owned(),
        936 => "gbk".to_owned(),
        949 => "euc-kr".to_owned(),
        950 => "big5".to_owned(),
        n => format!("windows-{n}"),
    };
    let encoding =
        encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

/// UTF-8 with or without a BOM, UTF-16 with one, else Windows-1252. A file with NUL bytes is not
/// text.
pub(super) fn decode(bytes: &[u8]) -> Result<String, SkipReason> {
    let not_text = || SkipReason::Unreadable("it is not a text file".into());
    let utf16 = |b: &[u8], read: fn([u8; 2]) -> u16| {
        let units = b.as_chunks::<2>().0.iter().map(|c| read(*c));
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|_| not_text())
    };
    let text = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => {
            String::from_utf8(rest.to_vec()).map_err(|_| not_text())?
        }
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes)?,
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes)?,
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => bytes
                .iter()
                .map(|&b| match b {
                    0x80..=0x9f => CP1252
                        .get(usize::from(b - 0x80))
                        .copied()
                        .unwrap_or('\u{fffd}'),
                    b => char::from(b),
                })
                .collect(),
        },
    };
    if text.contains('\0') {
        return Err(not_text());
    }
    Ok(text)
}

/// File name without its extension, as a title.
pub(super) fn stem(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    normalise(&stem.replace('_', " "))
}

/// The first line is the title when a blank line follows it and it is not part of the words.
fn title_line(text: &str) -> Option<(String, String)> {
    let mut lines = split_lines(text).map(normalise).peekable();
    while lines.next_if(String::is_empty).is_some() {}
    let first = lines.next()?;
    let named = first
        .split_once(':')
        .filter(|(k, v)| k.trim().eq_ignore_ascii_case("title") && !v.trim().is_empty());
    let title = match named {
        Some((_, v)) => v.trim().to_owned(),
        None => {
            let plain = lines.peek().is_some_and(String::is_empty)
                && first.chars().count() <= 90
                && !first.starts_with(['>', '['])
                && !first.starts_with(|c: char| c.is_ascii_digit())
                && first.chars().any(char::is_alphabetic)
                && heading(&first, &[]).is_none();
            if !plain {
                return None;
            }
            first
        }
    };
    let rest = lines.collect::<Vec<_>>().join("\n");
    (!rest.trim().is_empty()).then_some((title, rest))
}

pub(super) fn read(
    text: &str,
    name: &str,
    options: &ReadOptions,
) -> Result<IncomingSong, SkipReason> {
    let parse_options = ParseOptions::lines(options.lines_per_slide);
    let whole = parse(text, &parse_options);
    let (title, parsed) = match (&whole.title, title_line(text)) {
        (Some(t), _) if whole.groups.iter().all(|g| g.name != "Title") => (t.clone(), whole),
        (_, Some((title, rest))) => {
            let p = parse(&rest, &parse_options);
            // A lone line, a gap and nothing sung after it: the line was the song.
            if p.is_empty() {
                (stem(name), whole)
            } else {
                (title, p)
            }
        }
        _ => (stem(name), whole),
    };
    if parsed.is_empty() {
        return Err(SkipReason::NoWords);
    }
    let song = Song::new(&title, &parsed);
    if song.credits.rights == Rights::NotPermitted && !options.include_not_permitted {
        return Err(SkipReason::NotPermitted);
    }
    song.check()?;
    Ok(IncomingSong {
        song,
        source: name.to_owned(),
        removed: parsed.removed,
        notes: Vec::new(),
    })
}
