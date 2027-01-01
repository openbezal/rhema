//! The sentence model (LEAF by MongoDB, Apache-2.0): a six-layer BERT that turns a sentence into
//! [`DIM`] numbers. It is small enough to run here in plain Rust, so no other engine is shipped.
//!
//! The file is `RHLEAF01`, the vocabulary, then the weights in the order [`Net::read`] takes them:
//! tables row by row, each row a scale and one byte per number; lists as plain numbers.
//!
//! The file stays in memory as it is. A table is made into full numbers, four times the size, only
//! while it is multiplied by, which takes a small part of the time the multiplying does.

use std::path::Path;

use ndarray::{Array1, Array2, ArrayView2, Axis, Slice, aview1};
use sha2::{Digest, Sha256};

use crate::MeaningError;
use crate::words::Pieces;

/// How many numbers describe a sentence.
pub const DIM: usize = 768;
const MAGIC: &[u8; 8] = b"RHLEAF01";
const LAYERS: usize = 6;
const HEADS: usize = 12;
const WIDTH: usize = 384;
const INNER: usize = 1536;
const POSITIONS: usize = 512;
const EPSILON: f32 = 1e-12;
/// What the model expects in front of a question. Verses get nothing.
const QUESTION: &str = "Represent this sentence for searching relevant passages: ";
const MOST_PIECES: usize = 256;

/// Where a table is in the file.
#[derive(Clone, Copy)]
struct Table {
    at: usize,
    rows: usize,
    columns: usize,
}

/// `x · weight + bias`
struct Linear {
    weight: Table,
    bias: Array1<f32>,
}

struct Norm {
    scale: Array1<f32>,
    shift: Array1<f32>,
}

struct Layer {
    query: Linear,
    key: Linear,
    value: Linear,
    out: Linear,
    after_attention: Norm,
    widen: Linear,
    narrow: Linear,
    after_mlp: Norm,
}

struct Net {
    words: Table,
    /// Added at each position; the kind of sentence, always the first, is already in it.
    positions: Table,
    norm: Norm,
    layers: Vec<Layer>,
    last: Linear,
}

pub struct Model {
    file: Vec<u8>,
    pieces: Pieces,
    net: Net,
}

/// The file, and room for one table at a time in full numbers.
struct Bench<'a> {
    file: &'a [u8],
    full: Vec<f32>,
}

/// Bytes of a row's scale.
const SCALE: usize = 4;

/// The numbers of one row as the file has it.
fn unpack(row: &[u8]) -> impl Iterator<Item = f32> {
    let (scale, numbers) = row.split_first_chunk::<SCALE>().expect("a table has whole rows");
    let scale = f32::from_le_bytes(*scale);
    numbers.iter().map(move |b| f32::from(i8::from_le_bytes([*b])) * scale)
}

impl Table {
    fn bytes(self) -> Option<usize> {
        self.columns.checked_add(SCALE)?.checked_mul(self.rows)
    }

    fn row(self, file: &[u8], n: usize) -> impl Iterator<Item = f32> {
        assert!(n < self.rows);
        let long = self.columns + SCALE;
        unpack(&file[self.at + n * long..][..long])
    }

    fn full<'a>(self, desk: &'a mut Bench<'_>) -> ArrayView2<'a, f32> {
        let long = self.columns + SCALE;
        desk.full.resize(self.rows * self.columns, 0.0);
        let rows = desk.file[self.at..][..self.rows * long].chunks_exact(long);
        for (full, row) in desk.full.chunks_exact_mut(self.columns).zip(rows) {
            full.iter_mut().zip(unpack(row)).for_each(|(x, n)| *x = n);
        }
        aview1(&desk.full).into_shape_with_order((self.rows, self.columns)).expect("the size it was made")
    }
}

impl Linear {
    fn run(&self, desk: &mut Bench<'_>, x: ArrayView2<f32>) -> Array2<f32> {
        x.dot(&self.weight.full(desk)) + &self.bias
    }
}

impl Norm {
    fn run(&self, mut x: Array2<f32>) -> Array2<f32> {
        for mut row in x.rows_mut() {
            let mean = row.sum() / WIDTH as f32;
            row -= mean;
            let spread = (row.dot(&row) / WIDTH as f32 + EPSILON).sqrt();
            row /= spread;
        }
        x * &self.scale + &self.shift
    }
}

impl Layer {
    fn run(&self, desk: &mut Bench<'_>, x: Array2<f32>) -> Array2<f32> {
        let each = WIDTH / HEADS;
        let (q, k, v) = (self.query.run(desk, x.view()), self.key.run(desk, x.view()), self.value.run(desk, x.view()));
        let mut seen = Array2::zeros(x.dim());
        for h in 0..HEADS {
            let part = Slice::from(h * each..(h + 1) * each);
            let mut look = q.slice_axis(Axis(1), part).dot(&k.slice_axis(Axis(1), part).t()) / (each as f32).sqrt();
            for mut row in look.rows_mut() {
                let top = row.fold(f32::MIN, |a, b| a.max(*b));
                row.mapv_inplace(|a| (a - top).exp());
                let sum = row.sum();
                row /= sum;
            }
            seen.slice_axis_mut(Axis(1), part).assign(&look.dot(&v.slice_axis(Axis(1), part)));
        }
        let x = self.after_attention.run(x + self.out.run(desk, seen.view()));
        let mut wide = self.widen.run(desk, x.view());
        wide.mapv_inplace(gelu);
        let more = self.narrow.run(desk, wide.view());
        self.after_mlp.run(x + more)
    }
}

/// `x · Φ(x)`, with the error function to about 1e-7 (Abramowitz and Stegun 7.1.26).
fn gelu(x: f32) -> f32 {
    let z = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4))));
    let erf = (1.0 - poly * (-z * z).exp()).copysign(x);
    0.5 * x * (1.0 + erf)
}

/// Takes the file apart from the front.
struct Reader<'a> {
    file: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn number(&mut self) -> Option<f32> {
        let n = self.file.get(self.at..)?.first_chunk()?;
        self.at += n.len();
        Some(f32::from_le_bytes(*n))
    }

    fn list(&mut self, n: usize) -> Option<Array1<f32>> {
        (0..n).map(|_| self.number()).collect::<Option<Vec<_>>>().map(Array1::from)
    }

    fn table(&mut self, rows: usize, columns: usize) -> Option<Table> {
        let t = Table { at: self.at, rows, columns };
        self.at = self.at.checked_add(t.bytes()?).filter(|end| *end <= self.file.len())?;
        Some(t)
    }

    fn linear(&mut self, from: usize, to: usize) -> Option<Linear> {
        Some(Linear { weight: self.table(from, to)?, bias: self.list(to)? })
    }

    fn norm(&mut self) -> Option<Norm> {
        Some(Norm { scale: self.list(WIDTH)?, shift: self.list(WIDTH)? })
    }
}

impl Net {
    fn read(r: &mut Reader<'_>, vocabulary: usize) -> Option<Self> {
        let net = Self {
            words: r.table(vocabulary, WIDTH)?,
            positions: r.table(POSITIONS, WIDTH)?,
            norm: r.norm()?,
            layers: (0..LAYERS)
                .map(|_| {
                    Some(Layer {
                        query: r.linear(WIDTH, WIDTH)?,
                        key: r.linear(WIDTH, WIDTH)?,
                        value: r.linear(WIDTH, WIDTH)?,
                        out: r.linear(WIDTH, WIDTH)?,
                        after_attention: r.norm()?,
                        widen: r.linear(WIDTH, INNER)?,
                        narrow: r.linear(INNER, WIDTH)?,
                        after_mlp: r.norm()?,
                    })
                })
                .collect::<Option<_>>()?,
            last: r.linear(WIDTH, DIM)?,
        };
        (r.at == r.file.len()).then_some(net)
    }
}

/// Puts a table in the file's form.
pub fn write_table(out: &mut Vec<u8>, table: &[f32], columns: usize) {
    for row in table.chunks(columns) {
        let top = row.iter().fold(0f32, |a, b| a.max(b.abs())).max(f32::MIN_POSITIVE);
        let scale = top / 127.0;
        out.extend(scale.to_le_bytes());
        // Within ±127 by the choice of scale, so the cast is exact.
        out.extend(row.iter().map(|x| ((x / scale).round() as i8).to_le_bytes()[0]));
    }
}

/// The front of the file, before the weights.
pub fn write_front(vocabulary: &str) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend((vocabulary.len() as u32).to_le_bytes());
    out.extend(vocabulary.as_bytes());
    out
}

impl Model {
    /// The model and the sha256 of its file, so an index is only used with the model that made it.
    pub fn load(path: &Path) -> Result<(Self, [u8; 32]), MeaningError> {
        let file = std::fs::read(path).map_err(|e| MeaningError::File(path.into(), e))?;
        let fingerprint = Sha256::digest(&file).into();
        let model = Self::parse(file).ok_or_else(|| MeaningError::NotAModel(path.into()))?;
        Ok((model, fingerprint))
    }

    fn parse(file: Vec<u8>) -> Option<Self> {
        let (n, rest) = file.strip_prefix(MAGIC)?.split_first_chunk::<4>()?;
        let (vocabulary, rest) = rest.split_at_checked(usize::try_from(u32::from_le_bytes(*n)).ok()?)?;
        let vocabulary = std::str::from_utf8(vocabulary).ok()?;
        let at = file.len() - rest.len();
        let net = Net::read(&mut Reader { file: &file, at }, vocabulary.lines().count())?;
        let pieces = Pieces::new(vocabulary)?;
        Some(Self { file, pieces, net })
    }

    /// Something a person said, to find verses with.
    pub fn said(&self, text: &str) -> Vec<f32> {
        self.numbers(&format!("{QUESTION}{text}"))
    }

    /// A verse, to be found.
    pub fn verse(&self, text: &str) -> Vec<f32> {
        self.numbers(text)
    }

    fn numbers(&self, text: &str) -> Vec<f32> {
        let ids = self.pieces.cut(text, MOST_PIECES);
        let mut desk = Bench { file: &self.file, full: Vec::new() };
        let mut x = Array2::zeros((ids.len(), WIDTH));
        for (at, (mut row, id)) in x.rows_mut().into_iter().zip(&ids).enumerate() {
            let (place, word) = (self.net.positions.row(&self.file, at), self.net.words.row(&self.file, *id as usize));
            row.iter_mut().zip(place.zip(word)).for_each(|(x, (p, w))| *x = p + w);
        }
        let mut x = self.net.norm.run(x);
        for layer in &self.net.layers {
            x = layer.run(&mut desk, x);
        }
        let mean = x.sum_axis(Axis(0)) / ids.len() as f32;
        let v = self.net.last.run(&mut desk, mean.view().insert_axis(Axis(0)));
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
        v.iter().map(|x| x / len).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gelu_is_exact_enough() {
        for (x, y) in [(0.0, 0.0), (1.0, 0.841_344_7), (-1.0, -0.158_655_3), (3.0, 2.995_95), (-6.0, 0.0)] {
            assert!((gelu(x) - y).abs() < 1e-5, "{x}: {}", gelu(x));
        }
    }

    #[test]
    fn a_table_comes_back_within_half_a_step() {
        let t = [0.5, -1.0, 0.25, 0.0, 0.0, 0.0];
        let mut bytes = Vec::new();
        write_table(&mut bytes, &t, 3);
        let table = Reader { file: &bytes, at: 0 }.table(2, 3).unwrap();
        assert!(Reader { file: &bytes, at: 1 }.table(2, 3).is_none(), "cut short");
        // Room left over from a larger table does no harm.
        let mut desk = Bench { file: &bytes, full: vec![9.0; 100] };
        let back = table.full(&mut desk);
        assert_eq!(back.row(1).to_vec(), table.row(&bytes, 1).collect::<Vec<_>>());
        assert!(back.iter().zip(t).all(|(a, b)| (a - b).abs() <= 0.5 / 127.0));
    }

    #[test]
    fn anything_else_is_refused() {
        assert!(Model::parse(Vec::new()).is_none());
        assert!(Model::parse(b"RHLEAF01\xff\xff\xff\xff".to_vec()).is_none());
        assert!(Model::parse(write_front("[CLS]\n[SEP]\n[UNK]")).is_none());
    }
}
