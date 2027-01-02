//! Just enough zip for theme files: entries stored without compression (images and videos are
//! compressed already and the document is tiny). Any zip tool can open what this writes. Files go
//! through in small pieces, so a video is never in memory. Reading checks every length and
//! checksum, since the file may come from anywhere.

use std::io::{self, Read, Seek, SeekFrom, Write};

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
const END_LEN: u64 = 22;
/// Far more than the list of a theme file's few entries needs.
const MAX_LIST: u64 = 1 << 20;
const UTF8: u16 = 1 << 11;
/// 1 January 1980, the earliest date a zip can say.
const DATE: u16 = 0x21;
/// The most read at once.
pub const PIECE: usize = 1 << 20;

const TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg());
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// The checksum every zip entry carries.
#[derive(Clone, Copy)]
pub struct Crc(u32);

impl Crc {
    pub fn new() -> Crc {
        Crc(!0)
    }
    pub fn add(&mut self, bytes: &[u8]) {
        self.0 = bytes.iter().fold(self.0, |c, b| TABLE[((c ^ u32::from(*b)) & 0xff) as usize] ^ (c >> 8));
    }
    pub fn sum(self) -> u32 {
        !self.0
    }
}

fn u16s(out: &mut Vec<u8>, vs: &[u16]) {
    vs.iter().for_each(|v| out.extend(v.to_le_bytes()));
}
fn u32s(out: &mut Vec<u8>, vs: &[u32]) {
    vs.iter().for_each(|v| out.extend(v.to_le_bytes()));
}
fn too_big<T>(_: T) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "too large for a theme file")
}

/// Writes entries one after another.
pub struct Writer<W> {
    to: W,
    central: Vec<u8>,
    count: u16,
}

impl<W: Write + Seek> Writer<W> {
    pub fn new(to: W) -> Writer<W> {
        Writer { to, central: Vec::new(), count: 0 }
    }

    pub fn add(&mut self, name: &str, mut from: impl Read) -> io::Result<()> {
        let at = u32::try_from(self.to.stream_position()?).map_err(too_big)?;
        let name_len = u16::try_from(name.len()).map_err(too_big)?;
        let mut head = Vec::new();
        u32s(&mut head, &[LOCAL]);
        u16s(&mut head, &[20, UTF8, 0, 0, DATE]);
        u32s(&mut head, &[0, 0, 0]);
        u16s(&mut head, &[name_len, 0]);
        head.extend(name.as_bytes());
        self.to.write_all(&head)?;
        let (mut crc, mut len) = (Crc::new(), 0u64);
        let mut piece = vec![0; PIECE];
        loop {
            let n = from.read(&mut piece)?;
            if n == 0 {
                break;
            }
            crc.add(&piece[..n]);
            len += n as u64;
            self.to.write_all(&piece[..n])?;
        }
        // The checksum and length are only known now.
        let len = u32::try_from(len).map_err(too_big)?;
        let mut sums = Vec::new();
        u32s(&mut sums, &[crc.sum(), len, len]);
        self.to.seek(SeekFrom::Start(u64::from(at) + 14))?;
        self.to.write_all(&sums)?;
        self.to.seek(SeekFrom::End(0))?;
        u32s(&mut self.central, &[CENTRAL]);
        u16s(&mut self.central, &[20, 20, UTF8, 0, 0, DATE]);
        self.central.extend(&sums);
        u16s(&mut self.central, &[name_len, 0, 0, 0, 0]);
        u32s(&mut self.central, &[0, at]);
        self.central.extend(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        let at = u32::try_from(self.to.stream_position()?).map_err(too_big)?;
        let mut end = std::mem::take(&mut self.central);
        let len = end.len() as u32;
        u32s(&mut end, &[END]);
        u16s(&mut end, &[0, 0, self.count, self.count]);
        u32s(&mut end, &[len, at]);
        u16s(&mut end, &[0]);
        self.to.write_all(&end)?;
        self.to.flush()?;
        Ok(self.to)
    }
}

fn r16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn r32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Where one entry is.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub len: u64,
    crc: u32,
    start: u64,
}

/// A zip written by [`Writer`].
pub struct Archive<R> {
    from: R,
    pub entries: Vec<Entry>,
}

impl<R: Read + Seek> Archive<R> {
    /// `None` when it is anything else, is damaged, or was re-packed with compression.
    pub fn open(mut from: R) -> Option<Archive<R>> {
        let size = from.seek(SeekFrom::End(0)).ok()?;
        let mut bytes = |at: u64, len: u64| -> Option<Vec<u8>> {
            if at.checked_add(len)? > size {
                return None;
            }
            from.seek(SeekFrom::Start(at)).ok()?;
            let mut b = vec![0; usize::try_from(len).ok()?];
            from.read_exact(&mut b).ok()?;
            Some(b)
        };
        let tail_len = size.min(END_LEN + u64::from(u16::MAX));
        let tail = bytes(size - tail_len, tail_len)?;
        let last = tail.len().checked_sub(END_LEN as usize)?;
        let end = (0..=last).rev().find(|&i| r32(&tail, i) == Some(END))?;
        let (n, list_len, list_at) = (r16(&tail, end + 10)?, u64::from(r32(&tail, end + 12)?), u64::from(r32(&tail, end + 16)?));
        if list_len > MAX_LIST {
            return None;
        }
        let b = bytes(list_at, list_len)?;
        let (mut at, mut total, mut entries) = (0usize, 0u64, Vec::new());
        for _ in 0..n {
            if r32(&b, at)? != CENTRAL || r16(&b, at + 10)? != 0 {
                return None;
            }
            let (crc, len) = (r32(&b, at + 16)?, u64::from(r32(&b, at + 24)?));
            let (name_len, extra, comment) = (r16(&b, at + 28)?, r16(&b, at + 30)?, r16(&b, at + 32)?);
            let local = u64::from(r32(&b, at + 42)?);
            let name = std::str::from_utf8(b.get(at + 46..at + 46 + name_len)?).ok()?.to_owned();
            let head = bytes(local, 30)?;
            if r32(&head, 0)? != LOCAL {
                return None;
            }
            let start = local + 30 + r16(&head, 26)? as u64 + r16(&head, 28)? as u64;
            // Overlapping entries could make a small file unpack into a huge one.
            total = total.checked_add(len)?;
            if total > size || start.checked_add(len)? > size {
                return None;
            }
            entries.push(Entry { name, len, crc, start });
            at += 46 + name_len + extra + comment;
        }
        Some(Archive { from, entries })
    }

    pub fn find(&self, name: impl Fn(&str) -> bool) -> Option<Entry> {
        self.entries.iter().find(|e| name(&e.name)).cloned()
    }

    /// One entry, piece by piece. The end is an error when the checksum is wrong.
    pub fn read(&mut self, e: &Entry) -> io::Result<impl Read + '_> {
        self.from.seek(SeekFrom::Start(e.start))?;
        Ok(Checked { from: (&mut self.from).take(e.len), crc: Crc::new(), want: e.crc })
    }

    /// A small entry whole.
    pub fn bytes(&mut self, e: &Entry, most: u64) -> Option<Vec<u8>> {
        if e.len > most {
            return None;
        }
        let mut b = Vec::new();
        self.read(e).ok()?.read_to_end(&mut b).ok()?;
        Some(b)
    }
}

struct Checked<R> {
    from: io::Take<R>,
    crc: Crc,
    want: u32,
}

impl<R: Read> Read for Checked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf)?;
        self.crc.add(&buf[..n]);
        if n == 0 && !buf.is_empty() && (self.from.limit() > 0 || self.crc.sum() != self.want) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "damaged"));
        }
        Ok(n)
    }
}

#[cfg(test)]
pub fn small(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = Writer::new(io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        w.add(name, *bytes).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(b: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
        let mut a = Archive::open(io::Cursor::new(b))?;
        let entries = a.entries.clone();
        entries.iter().map(|e| Some((e.name.clone(), a.bytes(e, 1 << 20)?))).collect()
    }

    #[test]
    fn checksum_matches_the_standard() {
        let mut c = Crc::new();
        c.add(b"12345");
        c.add(b"6789");
        assert_eq!(c.sum(), 0xcbf4_3926);
    }

    #[test]
    fn round_trips_and_survives_damage() {
        let file = small(&[("theme.json", b"{}"), ("assets/a", &[7; 300])]);
        let back = read(&file).unwrap();
        assert_eq!((back.len(), back[1].0.as_str(), back[1].1.len()), (2, "assets/a", 300));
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
