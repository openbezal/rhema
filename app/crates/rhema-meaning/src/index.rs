//! The index file: what it was made from, the verse of each row, then half a byte per number.
//!
//! `RHMEANG2`, the model's sha256, how many numbers a row keeps, the number of sources and rows; per
//! source its code, its text's sha256 and its rows; per row book, chapter, verse; then the numbers,
//! two to a byte. Little-endian throughout.
//!
//! The model puts what matters most in its first numbers, so a row keeps only the first few.

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::Path;

use rhema_core::PassageRef;

use crate::model::DIM;
use crate::{MeaningError, Near};

const MAGIC: &[u8; 8] = b"RHMEANG2";
/// How many of the model's numbers a verse keeps.
pub const KEPT: usize = 256;
/// The largest number half a byte holds.
const TOP: f32 = 7.0;

/// One translation in the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub code: String,
    pub text_sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    pub model: [u8; 32],
    pub sources: Vec<Source>,
    refs: Vec<PassageRef>,
    kept: usize,
    /// `kept` per row, each between -7 and 7, two to a byte as in the file.
    numbers: Vec<u8>,
    /// How long each row is, to compare directions only.
    lengths: Vec<f32>,
}

/// Small whole numbers in the direction of `v`. A few of the largest are cut, so the rest are finer.
fn pack(v: &[f32]) -> Vec<i8> {
    let usual = (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt().max(f32::MIN_POSITIVE);
    let scale = TOP / (2.5 * usual);
    // Clamped first, so the cast is exact.
    v.iter().map(|x| (x * scale).round().clamp(-TOP, TOP) as i8).collect()
}

fn length(v: impl Iterator<Item = i8>) -> f32 {
    (v.map(|x| i32::from(x) * i32::from(x)).sum::<i32>() as f32).sqrt().max(1.0)
}

/// Two numbers in one byte, each 8 more than it is.
fn halves(numbers: &[i8]) -> impl Iterator<Item = u8> {
    let half = |n: i8| (n + 8).to_le_bytes()[0];
    numbers.as_chunks::<2>().0.iter().map(move |[a, b]| half(*a) << 4 | half(*b))
}

fn whole(bytes: &[u8]) -> impl Iterator<Item = i8> {
    let half = |b: u8| i8::from_le_bytes([b]) - 8;
    bytes.iter().flat_map(move |b| [half(b >> 4), half(b & 15)])
}

/// What is looked for, laid out to be compared with rows as they are stored.
struct Wanted {
    /// The numbers that meet the first half of each byte, and the second.
    first: Vec<i8>,
    second: Vec<i8>,
    /// What the 8 added to every stored number comes to.
    extra: i32,
}

/// Bytes whose products surely fit in 16 bits together: each gives at most 2 · 15 · 7.
const AT_ONCE: usize = 128;

impl Wanted {
    fn new(numbers: &[i8]) -> Self {
        let pairs = numbers.as_chunks::<2>().0;
        Self {
            first: pairs.iter().map(|p| p[0]).collect(),
            second: pairs.iter().map(|p| p[1]).collect(),
            extra: 8 * numbers.iter().map(|n| i32::from(*n)).sum::<i32>(),
        }
    }

    /// The products of the numbers of `row` with these, added up.
    fn dot(&self, row: &[u8]) -> i32 {
        let parts = row.chunks(AT_ONCE).zip(self.first.chunks(AT_ONCE)).zip(self.second.chunks(AT_ONCE));
        let sum = |((row, first), second): ((&[u8], &[i8]), &[i8])| {
            let products = row.iter().zip(first).zip(second);
            i32::from(products.map(|((b, x), y)| i16::from(b >> 4) * i16::from(*x) + i16::from(b & 15) * i16::from(*y)).sum::<i16>())
        };
        parts.map(sum).sum::<i32>() - self.extra
    }
}

impl Index {
    pub fn new(model: [u8; 32], sources: Vec<Source>) -> Self {
        Self::keeping(KEPT, model, sources)
    }

    pub fn keeping(kept: usize, model: [u8; 32], sources: Vec<Source>) -> Self {
        Self { model, sources, refs: Vec::new(), kept, numbers: Vec::new(), lengths: Vec::new() }
    }

    /// `v` holds the model's numbers for `verse`.
    pub fn push(&mut self, verse: PassageRef, v: &[f32]) {
        assert_eq!(v.len(), DIM);
        let row = pack(&v[..self.kept]);
        self.refs.push(verse);
        self.lengths.push(length(row.iter().copied()));
        self.numbers.extend(halves(&row));
    }

    pub fn len(&self) -> usize {
        self.refs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// The `k` closest verses, best first. A verse in several translations counts at its closest.
    pub fn nearest(&self, v: &[f32], k: usize) -> Vec<Near> {
        let q = pack(&v[..self.kept]);
        let long = length(q.iter().copied());
        let wanted = Wanted::new(&q);
        let mut best: HashMap<PassageRef, f32> = HashMap::new();
        // Only rows that can still make the list are kept, so the map stays small.
        let mut floor = f32::MIN;
        for ((row, verse), length) in self.numbers.chunks_exact(self.kept / 2).zip(&self.refs).zip(&self.lengths) {
            let cosine = wanted.dot(row) as f32 / (length * long);
            if cosine <= floor {
                continue;
            }
            let e = best.entry(*verse).or_insert(cosine);
            *e = cosine.max(*e);
            if best.len() >= (4 * k).max(64) {
                let mut all: Vec<f32> = best.values().copied().collect();
                all.sort_unstable_by(|a, b| b.total_cmp(a));
                floor = all[k.max(1) - 1];
                best.retain(|_, c| *c >= floor);
            }
        }
        let mut out: Vec<Near> = best.into_iter().map(|(verse, cosine)| Near { verse, cosine }).collect();
        out.sort_unstable_by(|a, b| b.cosine.total_cmp(&a.cosine).then(a.verse.cmp(&b.verse)));
        out.truncate(k);
        out
    }

    /// Written beside `path` first, so a failed build never leaves half an index.
    pub fn write(&self, path: &Path) -> Result<(), MeaningError> {
        let partial = path.with_extension("bin.partial");
        let write = || -> std::io::Result<()> {
            let mut f = BufWriter::new(std::fs::File::create(&partial)?);
            f.write_all(MAGIC)?;
            f.write_all(&self.model)?;
            f.write_all(&(self.kept as u32).to_le_bytes())?;
            f.write_all(&(self.sources.len() as u32).to_le_bytes())?;
            f.write_all(&(self.refs.len() as u32).to_le_bytes())?;
            for s in &self.sources {
                for text in [&s.code, &s.text_sha256] {
                    f.write_all(&(text.len() as u32).to_le_bytes())?;
                    f.write_all(text.as_bytes())?;
                }
            }
            for r in &self.refs {
                f.write_all(&[r.book])?;
                f.write_all(&r.chapter.to_le_bytes())?;
                f.write_all(&r.verse.to_le_bytes())?;
            }
            f.write_all(&self.numbers)?;
            f.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            std::fs::rename(&partial, path)
        };
        write().map_err(|e| MeaningError::File(path.into(), e))
    }

    pub fn read(path: &Path) -> Result<Self, MeaningError> {
        let bytes = std::fs::read(path).map_err(|e| MeaningError::File(path.into(), e))?;
        parse(bytes).ok_or_else(|| MeaningError::NotAnIndex(path.into()))
    }
}

/// `None` for anything but a whole, well-formed index. Its numbers stay where they were read.
fn parse(mut bytes: Vec<u8>) -> Option<Index> {
    fn number(rest: &mut &[u8]) -> Option<usize> {
        let (n, tail) = rest.split_first_chunk::<4>()?;
        *rest = tail;
        usize::try_from(u32::from_le_bytes(*n)).ok()
    }
    fn text(rest: &mut &[u8]) -> Option<String> {
        let n = number(rest)?;
        let (s, tail) = rest.split_at_checked(n)?;
        *rest = tail;
        String::from_utf8(s.to_vec()).ok()
    }
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let (model, tail) = rest.split_first_chunk::<32>()?;
    rest = tail;
    let (kept, sources, rows) = (number(&mut rest)?, number(&mut rest)?, number(&mut rest)?);
    if kept == 0 || kept > DIM || kept % 2 == 1 {
        return None;
    }
    let sources = (0..sources)
        .map(|_| Some(Source { code: text(&mut rest)?, text_sha256: text(&mut rest)? }))
        .collect::<Option<Vec<_>>>()?;
    let (refs, numbers) = rest.split_at_checked(rows.checked_mul(5)?)?;
    if numbers.len() != rows.checked_mul(kept / 2)? {
        return None;
    }
    let refs: Vec<PassageRef> = refs
        .as_chunks::<5>()
        .0
        .iter()
        .map(|r| PassageRef {
            book: r[0],
            chapter: u16::from_le_bytes([r[1], r[2]]),
            verse: u16::from_le_bytes([r[3], r[4]]),
        })
        .collect();
    let (model, front) = (*model, bytes.len() - numbers.len());
    bytes.drain(..front);
    bytes.shrink_to_fit();
    let lengths = bytes.chunks_exact(kept / 2).map(|row| length(whole(row))).collect();
    Some(Index { model, sources, refs, kept, numbers: bytes, lengths })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verse(n: u16) -> PassageRef {
        PassageRef { book: 1, chapter: 1, verse: n }
    }

    /// A direction of its own for each `n`, leaning a little towards the first.
    fn direction(n: usize) -> Vec<f32> {
        let mut v = vec![0.0; DIM];
        // Spread over several numbers, as the model's are.
        for i in 0..16 {
            v[(n * 8 + i) % KEPT] += 0.25;
        }
        v
    }

    fn sample() -> Index {
        let source = Source { code: "KJV".into(), text_sha256: "abc".into() };
        let mut ix = Index::new([7; 32], vec![source]);
        for n in 0..20 {
            ix.push(verse(n + 1), &direction(usize::from(n)));
        }
        ix
    }

    #[test]
    fn the_closest_verse_comes_first_and_once() {
        let mut ix = sample();
        ix.push(verse(4), &direction(3));
        let near = ix.nearest(&direction(3), 5);
        assert_eq!(near.len(), 5);
        assert_eq!(near[0].verse, verse(4));
        assert!((near[0].cosine - 1.0).abs() < 0.01, "{}", near[0].cosine);
        assert!(near[1..].iter().all(|n| n.verse != verse(4) && n.cosine < 0.6));
    }

    #[test]
    fn a_small_answer_is_the_same_as_a_full_sort() {
        let mut ix = Index::new([0; 32], vec![]);
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 / 65_536.0 * 0.2 - 0.1
        };
        for n in 0..900 {
            let v: Vec<f32> = (0..DIM).map(|_| next()).collect();
            ix.push(verse(n % 300 + 1), &v);
        }
        let q: Vec<f32> = (0..DIM).map(|_| next()).collect();
        assert_eq!(ix.nearest(&q, 8), ix.nearest(&q, 300)[..8]);
    }

    #[test]
    fn rows_are_compared_exactly_as_numbers_of_their_own() {
        for kept in [2, 254, 256, 258, DIM] {
            // Every number there is, and the largest together.
            let row: Vec<i8> = (0..kept).map(|i| (i * 7 % 15) as i8 - 7).collect();
            let wanted: Vec<i8> = (0..kept).map(|i| (i * 4 % 15) as i8 - 7).collect();
            for (row, wanted) in [(&row, &wanted), (&vec![7; kept], &vec![7; kept]), (&vec![7; kept], &vec![-7; kept])] {
                let bytes: Vec<u8> = halves(row).collect();
                assert_eq!(whole(&bytes).collect::<Vec<_>>(), *row);
                let plain: i32 = row.iter().zip(wanted).map(|(a, b)| i32::from(*a) * i32::from(*b)).sum();
                assert_eq!(Wanted::new(wanted).dot(&bytes), plain, "{kept}");
            }
        }
    }

    #[test]
    fn a_file_comes_back_whole_and_a_damaged_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("i.bin");
        let ix = sample();
        ix.write(&path).unwrap();
        assert_eq!(Index::read(&path).unwrap(), ix);
        let bytes = std::fs::read(&path).unwrap();
        for cut in [0, 7, 20, 44, 60, bytes.len() - 1] {
            assert!(parse(bytes[..cut].to_vec()).is_none(), "cut at {cut}");
        }
        let mut huge = bytes.clone();
        huge[48..52].fill(0xff);
        assert!(parse(huge).is_none());
    }
}
