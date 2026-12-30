//! Just enough zip for theme files: entries stored without compression (images are compressed
//! already and the document is tiny). Any zip tool can open what this writes. Reading checks
//! every length and checksum, since the file may come from anywhere.

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const END_LEN: usize = 22;

pub struct Entry {
    pub name: String,
    pub bytes: Vec<u8>,
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |mut c, b| {
        c ^= *b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg());
        }
        c
    })
}

fn u16s(out: &mut Vec<u8>, vs: &[u16]) {
    vs.iter().for_each(|v| out.extend(v.to_le_bytes()));
}
fn u32s(out: &mut Vec<u8>, vs: &[u32]) {
    vs.iter().for_each(|v| out.extend(v.to_le_bytes()));
}

/// Entries must total under 4 GiB; theme files are capped far below that.
pub fn write(entries: &[Entry]) -> Vec<u8> {
    const UTF8: u16 = 1 << 11;
    /// 1 January 1980, the earliest date a zip can say.
    const DATE: u16 = 0x21;
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for e in entries {
        let (at, crc, len) = (out.len() as u32, crc32(&e.bytes), e.bytes.len() as u32);
        u32s(&mut out, &[LOCAL]);
        u16s(&mut out, &[20, UTF8, 0, 0, DATE]);
        u32s(&mut out, &[crc, len, len]);
        u16s(&mut out, &[e.name.len() as u16, 0]);
        out.extend(e.name.as_bytes());
        out.extend(&e.bytes);
        u32s(&mut central, &[CENTRAL]);
        u16s(&mut central, &[20, 20, UTF8, 0, 0, DATE]);
        u32s(&mut central, &[crc, len, len]);
        u16s(&mut central, &[e.name.len() as u16, 0, 0, 0, 0]);
        u32s(&mut central, &[0, at]);
        central.extend(e.name.as_bytes());
    }
    let (at, len, n) = (out.len() as u32, central.len() as u32, entries.len() as u16);
    out.extend(central);
    u32s(&mut out, &[END]);
    u16s(&mut out, &[0, 0, n, n]);
    u32s(&mut out, &[len, at]);
    u16s(&mut out, &[0]);
    out
}

fn r16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn r32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// The entries of a zip written by [`write`]; `None` when it is anything else, is damaged, or
/// was re-packed with compression.
pub fn read(b: &[u8]) -> Option<Vec<Entry>> {
    let last = b.len().checked_sub(END_LEN)?;
    let end = (last.saturating_sub(u16::MAX as usize)..=last).rev().find(|&i| r32(b, i) == Some(END))?;
    let n = r16(b, end + 10)?;
    let mut at = r32(b, end + 16)? as usize;
    let mut out = Vec::new();
    let mut total = 0usize;
    for _ in 0..n {
        if r32(b, at)? != CENTRAL || r16(b, at + 10)? != 0 {
            return None;
        }
        let (crc, len) = (r32(b, at + 16)?, r32(b, at + 24)? as usize);
        let (name_len, extra, comment) = (r16(b, at + 28)?, r16(b, at + 30)?, r16(b, at + 32)?);
        let local = r32(b, at + 42)? as usize;
        let name = std::str::from_utf8(b.get(at + 46..at + 46 + name_len)?).ok()?.to_owned();
        if r32(b, local)? != LOCAL {
            return None;
        }
        let start = local + 30 + r16(b, local + 26)? + r16(b, local + 28)?;
        let bytes = b.get(start..start.checked_add(len)?)?;
        // Overlapping entries could make a small file unpack into a huge one.
        total = total.checked_add(len)?;
        if total > b.len() || crc32(bytes) != crc {
            return None;
        }
        out.push(Entry { name, bytes: bytes.to_vec() });
        at += 46 + name_len + extra + comment;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_the_standard() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn round_trips_and_survives_damage() {
        let file = write(&[Entry { name: "theme.json".into(), bytes: b"{}".to_vec() }, Entry { name: "assets/a".into(), bytes: vec![7; 300] }]);
        let back = read(&file).unwrap();
        assert_eq!((back.len(), back[1].name.as_str(), back[1].bytes.len()), (2, "assets/a", 300));
        for cut in 0..file.len() {
            assert!(read(&file[..cut]).is_none(), "cut at {cut}");
        }
        // Any single damaged byte is refused or harmless, and never a panic.
        for i in 0..file.len() {
            let mut bad = file.clone();
            bad[i] ^= 0xff;
            let _ = read(&bad);
        }
        let mut bad = file.clone();
        bad[30 + 10] ^= 0xff;
        assert!(read(&bad).is_none(), "a changed document fails its checksum");
    }
}
