//! Band-limited, stateful resampling to 16 kHz (STT-10, STT-12).
//!
//! A polyphase FIR built from a Kaiser-windowed sinc. Output sample `n` sits at input position
//! `n · M / L` (with `L / M` the reduced ratio `16000 / in_rate`), and is computed from a fixed
//! window of input samples in absolute coordinates. The filter state is the input history, which
//! carries across calls, so the output is bit-identical however the input is split into
//! callbacks.

use crate::OUTPUT_RATE;

/// Highest number of polyphase branches accepted. Covers every rate in STT-10 (11.025 kHz needs
/// 640); exotic rates whose reduced ratio needs more are refused.
const MAX_PHASES: u64 = 1024;

/// Stopband attenuation the filter is designed for, in dB. The spec asks for ≥ 60 dB at 8 kHz;
/// the margin covers f32 coefficient rounding.
const STOPBAND_DB: f64 = 80.0;

/// Native rates named in STT-10. Others are accepted if their ratio is small enough.
pub const SUPPORTED_RATES: [u32; 11] = [
    8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000,
];

/// The input rate cannot be resampled to 16 kHz with a bounded filter bank.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unsupported sample rate {0} Hz")]
pub struct UnsupportedRate(pub u32);

/// Streaming resampler from a native rate to 16 kHz mono.
#[derive(Debug, Clone)]
pub struct Resampler {
    in_rate: u32,
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    /// Native 16 kHz input bypasses the filter (STT-10).
    Bypass,
    Fir(Box<Fir>),
}

#[derive(Debug, Clone)]
struct Fir {
    /// Upsampling factor (phases).
    l: u64,
    /// Downsampling factor.
    m: u64,
    /// Taps per phase (even).
    taps: usize,
    half: i64,
    /// `l` rows of `taps` coefficients.
    table: Vec<f32>,
    /// Input history; `buf[0]` is absolute input index `buf_start`.
    buf: Vec<f32>,
    buf_start: i64,
    /// Index of the next output sample.
    next_out: u64,
}

impl Resampler {
    /// Builds a resampler from `in_rate` to 16 kHz.
    pub fn new(in_rate: u32) -> Result<Self, UnsupportedRate> {
        if in_rate == 0 {
            return Err(UnsupportedRate(in_rate));
        }
        if in_rate == OUTPUT_RATE {
            return Ok(Self {
                in_rate,
                kind: Kind::Bypass,
            });
        }
        let g = gcd(u64::from(in_rate), u64::from(OUTPUT_RATE));
        let l = u64::from(OUTPUT_RATE) / g;
        let m = u64::from(in_rate) / g;
        if l > MAX_PHASES {
            return Err(UnsupportedRate(in_rate));
        }
        let fs = f64::from(in_rate);
        let (fc, df) = cutoff(in_rate);
        // Kaiser length estimate: N = (A − 7.95) / (2.285 · Δω), Δω = 2π·df/fs.
        let n = (STOPBAND_DB - 7.95) / (2.285 * std::f64::consts::TAU * df / fs);
        let mut taps = n.ceil() as usize + 2;
        if taps % 2 == 1 {
            taps += 1;
        }
        let half = (taps / 2) as i64;
        let beta = 0.1102 * (STOPBAND_DB - 8.7);
        let i0_beta = bessel_i0(beta);
        let radius = half as f64;
        let norm_fc = fc / fs; // cycles per input sample
        let mut table = Vec::with_capacity(l as usize * taps);
        for phase in 0..l {
            let frac = phase as f64 / l as f64;
            let row_start = table.len();
            let mut sum = 0.0f64;
            let mut row = Vec::with_capacity(taps);
            for j in 0..taps {
                // Input index offset from the output position.
                let d = (j as f64 - radius + 1.0) - frac;
                let x = 2.0 * norm_fc * d;
                let sinc = if x.abs() < 1e-12 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let r = d / radius;
                let w = if r.abs() >= 1.0 {
                    0.0
                } else {
                    bessel_i0(beta * (1.0 - r * r).sqrt()) / i0_beta
                };
                let h = 2.0 * norm_fc * sinc * w;
                sum += h;
                row.push(h);
            }
            // Unity DC gain on every phase.
            table.extend(row.into_iter().map(|h| (h / sum) as f32));
            debug_assert_eq!(table.len() - row_start, taps);
        }
        Ok(Self {
            in_rate,
            kind: Kind::Fir(Box::new(Fir {
                l,
                m,
                taps,
                half,
                table,
                buf: vec![0.0; half as usize],
                buf_start: -half,
                next_out: 0,
            })),
        })
    }

    /// Native input rate.
    pub fn in_rate(&self) -> u32 {
        self.in_rate
    }

    /// Number of taps per output sample (0 for bypass). Exposed for diagnostics and tests.
    pub fn taps(&self) -> usize {
        match &self.kind {
            Kind::Bypass => 0,
            Kind::Fir(f) => f.taps,
        }
    }

    /// Feeds mono input at the native rate and appends every 16 kHz sample that can be
    /// computed so far to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        match &mut self.kind {
            Kind::Bypass => out.extend_from_slice(input),
            Kind::Fir(f) => f.process(input, out),
        }
    }
}

impl Fir {
    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.buf.extend_from_slice(input);
        let end = self.buf_start + self.buf.len() as i64; // exclusive
        loop {
            let pos = self.next_out * self.m;
            let base = (pos / self.l) as i64;
            if base + self.half >= end {
                break;
            }
            let phase = (pos % self.l) as usize;
            let start = (base - self.half + 1 - self.buf_start) as usize;
            let coefs = &self.table[phase * self.taps..(phase + 1) * self.taps];
            let window = &self.buf[start..start + self.taps];
            let mut acc = 0.0f32;
            for (c, x) in coefs.iter().zip(window) {
                acc += c * x;
            }
            out.push(acc);
            self.next_out += 1;
        }
        // Drop history no future output needs.
        let next_base = ((self.next_out * self.m) / self.l) as i64;
        let keep_from = next_base - self.half + 1;
        let drop = (keep_from - self.buf_start).clamp(0, self.buf.len() as i64) as usize;
        if drop > 0 {
            self.buf.drain(..drop);
            self.buf_start += drop as i64;
        }
    }
}

/// Passband edge + transition for a given input rate: (cutoff Hz, transition width Hz).
fn cutoff(in_rate: u32) -> (f64, f64) {
    let fs = f64::from(in_rate);
    if in_rate > OUTPUT_RATE {
        // Flat to 7 kHz, stopband from 8 kHz (STT-10).
        (7_500.0, 1_000.0)
    } else {
        // Upsampling: the input holds nothing above its own Nyquist; band-limit just below it.
        let df = 0.1 * fs;
        (0.5 * fs - 0.5 * df, df)
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Modified Bessel function of the first kind, order 0 (power series).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..200 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, freq: f64, secs: f64, amp: f64) -> Vec<f32> {
        let n = (f64::from(rate) * secs) as usize;
        (0..n)
            .map(|i| {
                (amp * (std::f64::consts::TAU * freq * i as f64 / f64::from(rate)).sin()) as f32
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Gain in dB of a tone at `freq` through the resampler, measured away from the edges.
    fn gain_db(rate: u32, freq: f64) -> f64 {
        let input = tone(rate, freq, 1.0, 0.5);
        let mut r = Resampler::new(rate).unwrap();
        let mut out = Vec::new();
        r.process(&input, &mut out);
        let mid = &out[2_000..out.len() - 2_000];
        20.0 * (rms(mid) / (0.5 / 2f64.sqrt())).log10()
    }

    #[test]
    fn every_listed_rate_builds() {
        for rate in SUPPORTED_RATES {
            let r = Resampler::new(rate).unwrap();
            assert_eq!(r.in_rate(), rate);
        }
        assert!(Resampler::new(0).is_err());
        assert!(Resampler::new(44_057).is_err());
    }

    /// A1: flat to 7 kHz within ±0.5 dB, ≥ 60 dB down from 8 kHz (48 kHz input).
    #[test]
    fn passband_and_stopband_48k() {
        for f in [50.0, 200.0, 1_000.0, 3_000.0, 5_000.0, 6_500.0, 7_000.0] {
            let g = gain_db(48_000, f);
            assert!(g.abs() <= 0.5, "{f} Hz: {g:.3} dB");
        }
        for f in [
            8_000.0, 8_500.0, 10_000.0, 12_000.0, 16_000.0, 20_000.0, 23_900.0,
        ] {
            let g = gain_db(48_000, f);
            assert!(g <= -60.0, "{f} Hz: {g:.1} dB");
        }
    }

    #[test]
    fn passband_and_stopband_44k1_and_96k() {
        for rate in [44_100, 96_000, 192_000] {
            for f in [100.0, 4_000.0, 7_000.0] {
                let g = gain_db(rate, f);
                assert!(g.abs() <= 0.5, "{rate}: {f} Hz: {g:.3} dB");
            }
            for f in [8_000.0, 11_000.0, 20_000.0] {
                let g = gain_db(rate, f);
                assert!(g <= -60.0, "{rate}: {f} Hz: {g:.1} dB");
            }
        }
    }

    #[test]
    fn upsampling_keeps_the_band() {
        for (rate, f) in [(8_000, 1_000.0), (11_025, 2_000.0), (16_000, 3_000.0)] {
            let g = gain_db(rate, f);
            assert!(g.abs() <= 0.5, "{rate}: {f} Hz: {g:.3} dB");
        }
    }

    #[test]
    fn output_length_tracks_ratio() {
        for rate in SUPPORTED_RATES {
            let mut r = Resampler::new(rate).unwrap();
            let mut out = Vec::new();
            r.process(&vec![0.1; rate as usize * 2], &mut out);
            let expect = 32_000i64;
            let delay = (r.taps() / 2) as i64 * 16_000 / rate as i64 + 2;
            assert!(
                (out.len() as i64 - expect).abs() <= delay,
                "{rate}: {} samples",
                out.len()
            );
        }
    }

    #[test]
    fn identical_regardless_of_split() {
        let input = tone(44_100, 440.0, 0.7, 0.8);
        let mut whole = Vec::new();
        Resampler::new(44_100).unwrap().process(&input, &mut whole);
        for size in [1, 7, 64, 441, 512, 1024, 4096] {
            let mut r = Resampler::new(44_100).unwrap();
            let mut out = Vec::new();
            for chunk in input.chunks(size) {
                r.process(chunk, &mut out);
            }
            assert_eq!(out, whole, "chunk size {size}");
        }
    }

    #[test]
    fn zeros_stay_exact_zeros() {
        let mut r = Resampler::new(48_000).unwrap();
        let mut out = Vec::new();
        r.process(&[0.0; 4_800], &mut out);
        assert!(out.iter().all(|v| *v == 0.0));
    }
}
