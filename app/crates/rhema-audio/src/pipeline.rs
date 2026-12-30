//! The fixed processing chain (STT-11):
//! convert → channel select/mix → resample → gain → re-chunk into 20 ms frames → clamp to i16.

use crate::channel::{ChannelMode, ChannelSelector};
use crate::resample::{Resampler, UnsupportedRate};
use crate::{FRAME_SAMPLES, Frame};

/// Gain limits in dB (STT-13).
pub const GAIN_MIN_DB: f32 = -20.0;
pub const GAIN_MAX_DB: f32 = 20.0;

/// Converts native-rate interleaved f32 audio into 16 kHz mono 20 ms [`Frame`]s.
#[derive(Debug, Clone)]
pub struct Pipeline {
    channels: u16,
    rate: u32,
    selector: ChannelSelector,
    resampler: Resampler,
    gain: f32,
    gain_db: f32,
    mono: Vec<f32>,
    resampled: Vec<f32>,
    pending: Vec<f32>,
    /// Whether any raw input sample since the last emitted frame was non-zero.
    raw_nonzero: bool,
    clipped: u64,
    seq: u64,
}

impl Pipeline {
    pub fn new(
        rate: u32,
        channels: u16,
        mode: ChannelMode,
        gain_db: f32,
    ) -> Result<Self, UnsupportedRate> {
        let mut p = Self {
            channels: channels.max(1),
            rate,
            selector: ChannelSelector::new(channels, rate, mode),
            resampler: Resampler::new(rate)?,
            gain: 1.0,
            gain_db: 0.0,
            mono: Vec::new(),
            resampled: Vec::new(),
            pending: Vec::with_capacity(FRAME_SAMPLES * 2),
            raw_nonzero: false,
            clipped: 0,
            seq: 0,
        };
        p.set_gain_db(gain_db);
        Ok(p)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Sets gain in dB, clamped to −20..=+20 (STT-13).
    pub fn set_gain_db(&mut self, db: f32) {
        let db = if db.is_finite() {
            db.clamp(GAIN_MIN_DB, GAIN_MAX_DB)
        } else {
            0.0
        };
        self.gain_db = db;
        self.gain = 10f32.powf(db / 20.0);
    }

    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }

    pub fn set_channel_mode(&mut self, mode: ChannelMode) {
        self.selector.set_mode(mode);
    }

    /// 1-based channel being followed, if the device has more than one channel.
    pub fn following(&self) -> Option<u16> {
        self.selector.following()
    }

    /// Samples that clipped after gain since the pipeline was built.
    pub fn clipped(&self) -> u64 {
        self.clipped
    }

    /// Feeds interleaved f32 samples in [−1, 1] and appends any completed frames to `out`.
    pub fn push(&mut self, interleaved: &[f32], out: &mut Vec<Frame>) {
        let push_nonzero = interleaved.iter().any(|v| *v != 0.0);
        let nonzero = self.raw_nonzero || push_nonzero;
        self.mono.clear();
        self.selector.process(interleaved, &mut self.mono);
        self.resampled.clear();
        self.resampler.process(&self.mono, &mut self.resampled);
        for v in &self.resampled {
            let g = v * self.gain;
            if g.abs() >= 1.0 {
                self.clipped += 1;
            }
            self.pending.push(g);
        }
        let mut start = 0;
        while self.pending.len() - start >= FRAME_SAMPLES {
            let mut samples = [0i16; FRAME_SAMPLES];
            for (dst, src) in samples
                .iter_mut()
                .zip(&self.pending[start..start + FRAME_SAMPLES])
            {
                *dst = to_i16(*src);
            }
            out.push(Frame {
                seq: self.seq,
                samples,
                digital_silence: !nonzero,
            });
            self.seq += 1;
            start += FRAME_SAMPLES;
        }
        // Raw input is attributed to the frames emitted by the same push; whatever is left
        // over carries forward (conservatively counting this push as non-zero).
        self.raw_nonzero = if start > 0 { push_nonzero } else { nonzero };
        self.pending.drain(..start);
    }
}

/// f32 in [−1, 1] → i16 with rounding and clamping.
pub fn to_i16(v: f32) -> i16 {
    (v * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, secs: f64) -> Vec<f32> {
        let n = (f64::from(rate) * secs) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                (0.4 * (std::f64::consts::TAU * 440.0 * t).sin()
                    + 0.2 * (std::f64::consts::TAU * 3_100.0 * t).sin()) as f32
            })
            .collect()
    }

    fn run(input: &[f32], rate: u32, channels: u16, chunk: usize) -> Vec<Frame> {
        let mut p = Pipeline::new(rate, channels, ChannelMode::Auto, 0.0).unwrap();
        let mut out = Vec::new();
        for c in input.chunks(chunk * usize::from(channels)) {
            p.push(c, &mut out);
        }
        out
    }

    /// STT-12 / A2: callback sizes 64/441/512/1024/4096 give the same 16 kHz output.
    #[test]
    fn output_independent_of_callback_size() {
        for rate in [44_100, 48_000] {
            let input = tone(rate, 2.0);
            let reference = run(&input, rate, 1, 4096);
            assert!(reference.len() >= 99, "{} frames", reference.len());
            for size in [64, 441, 512, 1024] {
                let frames = run(&input, rate, 1, size);
                assert!(frames.len().abs_diff(reference.len()) <= 1);
                for (a, b) in frames.iter().zip(&reference) {
                    for (x, y) in a.samples.iter().zip(&b.samples) {
                        assert!(
                            (i32::from(*x) - i32::from(*y)).abs() <= 1,
                            "rate {rate} size {size}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn stereo_is_split_the_same_way() {
        let mono = tone(48_000, 1.0);
        let stereo: Vec<f32> = mono.iter().flat_map(|v| [*v, *v * 0.5]).collect();
        let a = run(&stereo, 48_000, 2, 333);
        let b = run(&stereo, 48_000, 2, 4096);
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.samples == y.samples));
    }

    #[test]
    fn frames_are_20ms_and_sequenced() {
        let frames = run(&tone(16_000, 1.0), 16_000, 1, 100);
        assert_eq!(frames.len(), 50);
        assert!(frames.iter().enumerate().all(|(i, f)| f.seq == i as u64));
    }

    #[test]
    fn gain_and_clipping() {
        let mut p = Pipeline::new(16_000, 1, ChannelMode::Auto, 6.0).unwrap();
        let mut out = Vec::new();
        p.push(&vec![0.75; 320], &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].samples[0], i16::MAX);
        assert_eq!(p.clipped(), 320);
        p.set_gain_db(100.0);
        assert_eq!(p.gain_db(), GAIN_MAX_DB);
        p.set_gain_db(f32::NAN);
        assert_eq!(p.gain_db(), 0.0);
    }

    #[test]
    fn digital_silence_flag_tracks_raw_input() {
        let mut p = Pipeline::new(48_000, 1, ChannelMode::Auto, 0.0).unwrap();
        let mut out = Vec::new();
        p.push(&vec![0.0; 9_600], &mut out);
        assert!(!out.is_empty());
        assert!(
            out.iter()
                .all(|f| f.digital_silence && f.samples.iter().all(|s| *s == 0))
        );
        out.clear();
        // Very quiet but non-zero input is *not* digital silence, even if it rounds to 0.
        p.push(&vec![1e-7; 9_600], &mut out);
        assert!(out.iter().any(|f| !f.digital_silence));
    }

    #[test]
    fn clamp_rounds() {
        assert_eq!(to_i16(1.5), i16::MAX);
        assert_eq!(to_i16(-1.5), i16::MIN);
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(0.5), 16_384);
    }
}
