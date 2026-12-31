//! The index file: what it was made from, the verse of each row, then one byte per number.
//!
//! `RHMEANG1`, the model's sha256, the number of sources and rows; per source its code, its text's
//! sha256 and its rows; per row book, chapter, verse; then the numbers. Little-endian throughout.

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::Path;

use rhema_core::PassageRef;

use crate::model::DIM;
use crate::{MeaningError, Near};

const MAGIC: &[u8; 8] = b"RHMEANG1";
/// A number between -1 and 1 kept in one byte. The numbers are small, so a sentence's largest one
/// is well inside this range.
const SCALE: f32 = 127.0 / 0.4;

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
    /// `DIM` per row.
    numbers: Vec<i8>,
}

fn pack(v: &[f32]) -> impl Iterator<Item = i8> {
    // Clamped to ±127 first, so the cast is exact.
    v.iter().map(|x| (x * SCALE).round().clamp(-127.0, 127.0) as i8)
}

impl Index {
    pub fn new(model: [u8; 32], sources: Vec<Source>) -> Self {
        Self { model, sources, refs: Vec::new(), numbers: Vec::new() }
    }

    /// `v` holds the model's numbers for `verse`.
    pub fn push(&mut self, verse: PassageRef, v: &[f32]) {
        assert_eq!(v.len(), DIM);
        self.refs.push(verse);
        self.numbers.extend(pack(v));
    }

    pub fn len(&self) -> usize {
        self.refs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    /// The `k` closest verses, best first. A verse in several translations counts at its closest.
    pub fn nearest(&self, v: &[f32], k: usize) -> Vec<Near> {
        let q: Vec<i8> = pack(v).collect();
        let mut best: HashMap<PassageRef, i32> = HashMap::new();
        // Only rows that can still make the list are kept, so the map stays small.
        let mut floor = i32::MIN;
        for (row, verse) in self.numbers.as_chunks::<DIM>().0.iter().zip(&self.refs) {
            let dot: i32 = row.iter().zip(&q).map(|(a, b)| i32::from(*a) * i32::from(*b)).sum();
            if dot <= floor {
                continue;
            }
            let e = best.entry(*verse).or_insert(dot);
            *e = dot.max(*e);
            if best.len() >= (4 * k).max(64) {
                let mut all: Vec<i32> = best.values().copied().collect();
                all.sort_unstable_by(|a, b| b.cmp(a));
                floor = all[k.max(1) - 1];
                best.retain(|_, d| *d >= floor);
            }
        }
        let mut out: Vec<(PassageRef, i32)> = best.into_iter().collect();
        out.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out.truncate(k);
        out.into_iter().map(|(verse, d)| Near { verse, cosine: d as f32 / (SCALE * SCALE) }).collect()
    }

    /// Written beside `path` first, so a failed build never leaves half an index.
    pub fn write(&self, path: &Path) -> Result<(), MeaningError> {
        let partial = path.with_extension("bin.partial");
        let write = || -> std::io::Result<()> {
            let mut f = BufWriter::new(std::fs::File::create(&partial)?);
            f.write_all(MAGIC)?;
            f.write_all(&self.model)?;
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
            let bytes: Vec<u8> = self.numbers.iter().map(|n| n.to_le_bytes()[0]).collect();
            f.write_all(&bytes)?;
            f.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            std::fs::rename(&partial, path)
        };
        write().map_err(|e| MeaningError::File(path.into(), e))
    }

    pub fn read(path: &Path) -> Result<Self, MeaningError> {
        let bytes = std::fs::read(path).map_err(|e| MeaningError::File(path.into(), e))?;
        parse(&bytes).ok_or_else(|| MeaningError::NotAnIndex(path.into()))
    }
}

/// `None` for anything but a whole, well-formed index.
fn parse(bytes: &[u8]) -> Option<Index> {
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
    let (sources, rows) = (number(&mut rest)?, number(&mut rest)?);
    let sources = (0..sources)
        .map(|_| Some(Source { code: text(&mut rest)?, text_sha256: text(&mut rest)? }))
        .collect::<Option<Vec<_>>>()?;
    let (refs, numbers) = rest.split_at_checked(rows.checked_mul(5)?)?;
    if numbers.len() != rows.checked_mul(DIM)? {
        return None;
    }
    let refs = refs
        .as_chunks::<5>()
        .0
        .iter()
        .map(|r| PassageRef {
            book: r[0],
            chapter: u16::from_le_bytes([r[1], r[2]]),
            verse: u16::from_le_bytes([r[3], r[4]]),
        })
        .collect();
    let numbers = numbers.iter().map(|b| i8::from_le_bytes([*b])).collect();
    Some(Index { model: *model, sources, refs, numbers })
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
            v[(n * 16 + i) % DIM] += 0.25;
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
        assert!(near[1..].iter().all(|n| n.verse != verse(4) && n.cosine < 0.1));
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
    fn a_file_comes_back_whole_and_a_damaged_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("i.bin");
        let ix = sample();
        ix.write(&path).unwrap();
        assert_eq!(Index::read(&path).unwrap(), ix);
        let bytes = std::fs::read(&path).unwrap();
        for cut in [0, 7, 20, 44, 60, bytes.len() - 1] {
            assert!(parse(&bytes[..cut]).is_none(), "cut at {cut}");
        }
        let mut huge = bytes.clone();
        huge[44..48].fill(0xff);
        assert!(parse(&huge).is_none());
    }
}
