//! UTC timestamps in the one log format the diagnostics parser understands (REL-50).
//!
//! `[YYYY-MM-DD][HH:MM:SS.mmm]` — UTC, millisecond precision. Archive names use
//! `YYYY-MM-DD_HH-MM-SS` (REL-51).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use time::OffsetDateTime;

/// Width of `[YYYY-MM-DD][HH:MM:SS.mmm]`.
pub const STAMP_LEN: usize = 26;

fn utc(t: SystemTime) -> OffsetDateTime {
    let ms = epoch_ms(t);
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Milliseconds since the Unix epoch (negative before 1970).
pub fn epoch_ms(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// `[2026-12-30][09:02:11.042]`
pub fn log_stamp(t: SystemTime) -> String {
    let d = utc(t);
    format!(
        "[{:04}-{:02}-{:02}][{:02}:{:02}:{:02}.{:03}]",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute(),
        d.second(),
        d.millisecond()
    )
}

/// `2026-12-30_09-02-11`, used in rotated archive names.
pub fn archive_stamp(t: SystemTime) -> String {
    let d = utc(t);
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

/// Parses the leading stamp of a log line into epoch milliseconds. Lines that do not start with a
/// stamp are continuation lines of the record above them.
pub fn parse_log_stamp(line: &str) -> Option<i64> {
    let b = line.as_bytes();
    if b.len() < STAMP_LEN
        || b.first() != Some(&b'[')
        || b.get(11) != Some(&b']')
        || b.get(12) != Some(&b'[')
        || b.get(25) != Some(&b']')
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let s = line.get(r)?;
        if !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let (y, mo, d) = (num(1..5)?, num(6..8)?, num(9..11)?);
    let (h, mi, s, ms) = (num(13..15)?, num(16..18)?, num(19..21)?, num(22..25)?);
    if line.get(5..6)? != "-"
        || line.get(8..9)? != "-"
        || line.get(15..16)? != ":"
        || line.get(18..19)? != ":"
        || line.get(21..22)? != "."
    {
        return None;
    }
    let month = time::Month::try_from(u8::try_from(mo).ok()?).ok()?;
    let date = time::Date::from_calendar_date(i32::try_from(y).ok()?, month, u8::try_from(d).ok()?)
        .ok()?;
    let tod = time::Time::from_hms_milli(
        u8::try_from(h).ok()?,
        u8::try_from(mi).ok()?,
        u8::try_from(s).ok()?,
        u16::try_from(ms).ok()?,
    )
    .ok()?;
    let dt = time::PrimitiveDateTime::new(date, tod).assume_utc();
    i64::try_from(dt.unix_timestamp_nanos() / 1_000_000).ok()
}

/// `SystemTime` from epoch milliseconds (test and cutoff helper).
pub fn from_epoch_ms(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH + Duration::from_millis(ms.unsigned_abs())
    } else {
        UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_utc_with_milliseconds() {
        // 2026-12-30T09:02:11.042Z
        let t = from_epoch_ms(1_798_621_331_042);
        assert_eq!(log_stamp(t), "[2026-12-30][09:02:11.042]");
        assert_eq!(archive_stamp(t), "2026-12-30_09-02-11");
        assert_eq!(log_stamp(t).len(), STAMP_LEN);
    }

    #[test]
    fn parse_round_trips() {
        let t = from_epoch_ms(1_798_621_331_042);
        let line = format!("{}[rhema][INFO] hi", log_stamp(t));
        assert_eq!(parse_log_stamp(&line), Some(1_798_621_331_042));
    }

    #[test]
    fn rejects_non_stamps() {
        for l in [
            "",
            "   at foo",
            "[2026-12-30]",
            "[2026-13-30][09:02:11.042]x",
            "[2026-1a-30][09:02:11.042]x",
            "[2026-12-30][09:02:11,042]x",
        ] {
            assert_eq!(parse_log_stamp(l), None, "{l:?}");
        }
    }
}
