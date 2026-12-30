//! RFC 3339 UTC timestamps for journal rows and documents.

use std::time::{SystemTime, UNIX_EPOCH};

use time::OffsetDateTime;

fn dt(t: SystemTime, offset_secs: i32) -> OffsetDateTime {
    let ns = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i128::try_from(d.as_nanos()).unwrap_or(0),
        Err(e) => -i128::try_from(e.duration().as_nanos()).unwrap_or(0),
    };
    OffsetDateTime::from_unix_timestamp_nanos(ns + i128::from(offset_secs) * 1_000_000_000)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// `2026-12-27T11:14:03.042Z`
pub fn rfc3339(t: SystemTime) -> String {
    let d = dt(t, 0);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute(),
        d.second(),
        d.millisecond()
    )
}

pub fn now() -> String {
    rfc3339(SystemTime::now())
}

/// `2026-12-27 09:02` shifted by `offset_secs` (the caller's local offset).
pub fn local_minutes(t: SystemTime, offset_secs: i32) -> String {
    let d = dt(t, offset_secs);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute()
    )
}

/// Parses the RFC 3339 form this crate writes (`…T…Z`, optional fraction).
pub fn parse_rfc3339(s: &str) -> Option<SystemTime> {
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        s.get(r)
            .filter(|x| x.bytes().all(|c| c.is_ascii_digit()))?
            .parse()
            .ok()
    };
    let (y, mo, d, h, mi, se) = (
        num(0..4)?,
        num(5..7)?,
        num(8..10)?,
        num(11..13)?,
        num(14..16)?,
        num(17..19)?,
    );
    if s.get(10..11)? != "T" || !s.ends_with('Z') {
        return None;
    }
    let frac = s.get(19..s.len() - 1).unwrap_or_default();
    let ms = match frac.strip_prefix('.') {
        Some(f) if !f.is_empty() && f.bytes().all(|c| c.is_ascii_digit()) => {
            let padded: String = f.chars().chain(std::iter::repeat('0')).take(3).collect();
            padded.parse::<u16>().ok()?
        }
        None if frac.is_empty() => 0,
        _ => return None,
    };
    let date = time::Date::from_calendar_date(
        i32::try_from(y).ok()?,
        time::Month::try_from(u8::try_from(mo).ok()?).ok()?,
        u8::try_from(d).ok()?,
    )
    .ok()?;
    let tod = time::Time::from_hms_milli(
        u8::try_from(h).ok()?,
        u8::try_from(mi).ok()?,
        u8::try_from(se).ok()?,
        ms,
    )
    .ok()?;
    let ns = time::PrimitiveDateTime::new(date, tod)
        .assume_utc()
        .unix_timestamp_nanos();
    let ns = u64::try_from(ns).ok()?;
    Some(UNIX_EPOCH + std::time::Duration::from_nanos(ns))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn round_trip() {
        let t = UNIX_EPOCH + Duration::from_millis(1_798_621_331_042);
        let s = rfc3339(t);
        assert_eq!(s, "2026-12-30T09:02:11.042Z");
        assert_eq!(parse_rfc3339(&s), Some(t));
        assert_eq!(
            parse_rfc3339("2026-12-30T09:02:11Z"),
            Some(UNIX_EPOCH + Duration::from_secs(1_798_621_331))
        );
        assert_eq!(parse_rfc3339("2026-12-30 09:02:11Z"), None);
        assert_eq!(local_minutes(t, 3600), "2026-12-30 10:02");
    }
}
