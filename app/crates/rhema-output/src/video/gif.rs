//! An animated GIF, one picture at a time. Only the file itself (as large as an image may be)
//! and the picture on show are in memory, however long the animation is.

use std::path::Path;
use std::sync::Arc;

use rune_codecs::DecodeLimits;
use rune_codecs::gif::{DisposalMethod, GifFrameInfo, OwnedGifDecoder};

use super::{Decoder, Picture};

/// The largest GIF file.
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 3840 * 2160;
/// Browsers show pictures that ask for less than 20 ms for 100 ms, and GIFs are made for them.
const SHORTEST: u16 = 2;
const INSTEAD: u16 = 10;

pub struct Gif {
    bytes: Arc<[u8]>,
    reader: OwnedGifDecoder<Arc<[u8]>>,
    size: (usize, usize),
    canvas: Vec<u8>,
    patch: Vec<u8>,
    /// The canvas before the picture on show, when it asks to be undone.
    before: Vec<u8>,
    shown: Option<GifFrameInfo>,
    /// Pictures shown since the start of the file.
    round: usize,
    /// Seconds the picture on show still has.
    left: f64,
}

fn reader(bytes: &Arc<[u8]>) -> Result<OwnedGifDecoder<Arc<[u8]>>, String> {
    let limits = DecodeLimits { max_width: MAX_SIDE, max_height: MAX_SIDE, max_pixels: MAX_PIXELS, ..DecodeLimits::default() };
    OwnedGifDecoder::new(bytes.clone(), limits).map_err(|e| e.to_string())
}

impl Gif {
    pub fn open(path: &Path) -> Result<Gif, String> {
        if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_BYTES {
            return Err("this GIF is too large".into());
        }
        Self::new(std::fs::read(path).map_err(|e| e.to_string())?.into())
    }

    fn new(bytes: Arc<[u8]>) -> Result<Gif, String> {
        let reader = reader(&bytes)?;
        let size = (usize::from(reader.width()), usize::from(reader.height()));
        if size.0 == 0 || size.1 == 0 {
            return Err("an empty GIF".into());
        }
        let canvas = vec![0; size.0 * size.1 * 4];
        Ok(Gif { bytes, reader, size, canvas, patch: Vec::new(), before: Vec::new(), shown: None, round: 0, left: 0.0 })
    }

    /// Put the next picture on the canvas, starting over at the end.
    fn advance(&mut self) -> Result<(), String> {
        let info = match self.reader.next_frame_into(&mut self.patch) {
            Ok(Some(i)) => i,
            // Many GIFs in the wild are cut short: play what there is.
            Ok(None) | Err(_) if self.round == 1 => {
                self.left = f64::MAX; // one picture: it never moves
                return Ok(());
            }
            Ok(None) | Err(_) if self.round > 1 => {
                self.round = 0;
                self.reader = reader(&self.bytes)?;
                self.canvas.fill(0);
                self.shown = None;
                self.reader.next_frame_into(&mut self.patch).map_err(|e| e.to_string())?.ok_or("no pictures")?
            }
            Ok(None) => return Err("no pictures".into()),
            Err(e) => return Err(e.to_string()),
        };
        if let Some(old) = self.shown.take() {
            match old.dispose {
                DisposalMethod::Background => self.each_row(&old, |row, _| row.fill(0)),
                DisposalMethod::Previous => std::mem::swap(&mut self.canvas, &mut self.before),
                DisposalMethod::None | DisposalMethod::Keep => {}
            }
        }
        if info.dispose == DisposalMethod::Previous {
            self.before.clone_from(&self.canvas);
        }
        self.each_row(&info, |row, patch| {
            for (to, from) in row.as_chunks_mut::<4>().0.iter_mut().zip(patch.as_chunks::<4>().0) {
                if from[3] != 0 {
                    *to = *from;
                }
            }
        });
        let delay = if info.delay < SHORTEST { INSTEAD } else { info.delay };
        self.left += f64::from(delay) / 100.0;
        self.shown = Some(info);
        self.round += 1;
        Ok(())
    }

    /// Each row of the canvas that `i` covers, with the same row of the patch.
    fn each_row(&mut self, i: &GifFrameInfo, f: impl Fn(&mut [u8], &[u8])) {
        let (left, width) = (usize::from(i.left), usize::from(i.width));
        let covered = width.min(self.size.0.saturating_sub(left));
        for y in 0..usize::from(i.height).min(self.size.1.saturating_sub(usize::from(i.top))) {
            let at = ((usize::from(i.top) + y) * self.size.0 + left) * 4;
            let patch = self.patch.get(y * width * 4..(y * width + covered) * 4).unwrap_or_default();
            if let Some(row) = self.canvas.get_mut(at..at + covered * 4) {
                f(row, patch);
            }
        }
    }
}

impl Decoder for Gif {
    fn next(&mut self, dt: f64) -> Result<Option<Picture>, String> {
        self.left -= dt;
        let mut moved = false;
        while self.shown.is_none() || self.left <= 1e-6 {
            let before = self.round;
            self.advance()?;
            moved |= self.round != before;
        }
        let picture = || Picture { width: self.size.0 as u32, height: self.size.1 as u32, rgba: Arc::from(self.canvas.as_slice()) };
        Ok(moved.then(picture))
    }

    fn wait(&self, at_least: f64) -> f64 {
        self.left.max(at_least)
    }
}
