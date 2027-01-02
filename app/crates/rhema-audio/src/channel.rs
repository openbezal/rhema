//! Channel selection for multi-channel devices (STT-09).

/// How a multi-channel device is reduced to mono. Channel numbers are **1-based**, as shown to
/// the operator ("Channel 5").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelMode {
    /// Follow the live channel (default).
    #[default]
    Auto,
    /// Average all channels.
    Mix,
    /// Always use this channel (1-based). Out-of-range numbers fall back to channel 1.
    Fixed(u16),
}

/// Analysis block for Auto, in ms. Time constants below are multiples of it.
const BLOCK_MS: u32 = 100;
/// RMS window Auto compares channels over.
const WINDOW_BLOCKS: usize = 10; // 1 s
/// Another channel must be louder for this long before Auto switches.
const SWITCH_AFTER_MS: u32 = 2_000;
/// "≥ 6 dB louder", as an energy (power) ratio: 10^(6/10).
const SWITCH_ENERGY_RATIO: f64 = 3.981_071_705_534_972;
/// Energies below this (≈ −120 dBFS) count as silence when comparing.
const ENERGY_FLOOR: f64 = 1e-12;

/// Reduces interleaved frames to mono according to a [`ChannelMode`].
///
/// Auto works on fixed blocks counted in input samples, so its decisions do not depend on how
/// the input is split into callbacks.
#[derive(Debug, Clone)]
pub struct ChannelSelector {
    channels: usize,
    mode: ChannelMode,
    /// 0-based channel currently followed by Auto.
    current: usize,
    block_len: usize,
    block_pos: usize,
    block_energy: Vec<f64>,
    /// Ring of the last `WINDOW_BLOCKS` block energies per channel.
    history: Vec<[f64; WINDOW_BLOCKS]>,
    history_pos: usize,
    history_filled: usize,
    candidate: Option<usize>,
    louder_ms: u32,
}

impl ChannelSelector {
    /// `channels` is the device channel count; `rate` its native sample rate.
    pub fn new(channels: u16, rate: u32, mode: ChannelMode) -> Self {
        let channels = usize::from(channels.max(1));
        Self {
            channels,
            mode,
            current: 0,
            block_len: (rate as usize * BLOCK_MS as usize / 1000).max(1),
            block_pos: 0,
            block_energy: vec![0.0; channels],
            history: vec![[0.0; WINDOW_BLOCKS]; channels],
            history_pos: 0,
            history_filled: 0,
            candidate: None,
            louder_ms: 0,
        }
    }

    pub fn mode(&self) -> ChannelMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ChannelMode) {
        self.mode = mode;
        self.candidate = None;
        self.louder_ms = 0;
    }

    /// The 1-based channel being used, or `None` for mono devices and Mix.
    pub fn following(&self) -> Option<u16> {
        if self.channels <= 1 {
            return None;
        }
        match self.mode {
            ChannelMode::Mix => None,
            ChannelMode::Auto => Some(self.current as u16 + 1),
            ChannelMode::Fixed(_) => Some(self.fixed_index() as u16 + 1),
        }
    }

    fn fixed_index(&self) -> usize {
        match self.mode {
            ChannelMode::Fixed(n) if n >= 1 && usize::from(n) <= self.channels => {
                usize::from(n) - 1
            }
            _ => 0,
        }
    }

    /// Appends one mono sample per interleaved frame of `data` to `out`.
    pub fn process(&mut self, data: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        if ch == 1 {
            out.extend_from_slice(data);
            return;
        }
        for frame in data.chunks_exact(ch) {
            if self.mode == ChannelMode::Auto {
                self.observe(frame);
            }
            let v = match self.mode {
                ChannelMode::Mix => frame.iter().sum::<f32>() / ch as f32,
                ChannelMode::Auto => frame[self.current],
                ChannelMode::Fixed(_) => frame[self.fixed_index()],
            };
            out.push(v);
        }
    }

    fn observe(&mut self, frame: &[f32]) {
        for (e, v) in self.block_energy.iter_mut().zip(frame) {
            *e += f64::from(*v) * f64::from(*v);
        }
        self.block_pos += 1;
        if self.block_pos < self.block_len {
            return;
        }
        // Block complete: push into the 1 s window and decide.
        for (c, e) in self.block_energy.iter_mut().enumerate() {
            self.history[c][self.history_pos] = *e / self.block_len as f64;
            *e = 0.0;
        }
        self.block_pos = 0;
        self.history_pos = (self.history_pos + 1) % WINDOW_BLOCKS;
        self.history_filled = (self.history_filled + 1).min(WINDOW_BLOCKS);

        let n = self.history_filled as f64;
        let window: Vec<f64> = self
            .history
            .iter()
            .map(|h| h.iter().sum::<f64>() / n)
            .collect();
        let (best, best_e) =
            window
                .iter()
                .copied()
                .enumerate()
                .fold(
                    (0, f64::MIN),
                    |acc, (i, e)| if e > acc.1 { (i, e) } else { acc },
                );
        let cur_e = window[self.current].max(ENERGY_FLOOR);
        let louder =
            best != self.current && best_e > ENERGY_FLOOR && best_e >= cur_e * SWITCH_ENERGY_RATIO;
        if !louder {
            self.candidate = None;
            self.louder_ms = 0;
            return;
        }
        if self.candidate != Some(best) {
            self.candidate = Some(best);
            self.louder_ms = 0;
        }
        self.louder_ms += BLOCK_MS;
        if self.louder_ms >= SWITCH_AFTER_MS {
            self.current = best;
            self.candidate = None;
            self.louder_ms = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interleave(channels: usize, secs: f64, rate: u32, live: usize) -> Vec<f32> {
        let n = (secs * f64::from(rate)) as usize;
        let mut v = Vec::with_capacity(n * channels);
        for i in 0..n {
            let s =
                (0.3 * (std::f64::consts::TAU * 300.0 * i as f64 / f64::from(rate)).sin()) as f32;
            for c in 0..channels {
                v.push(if c == live { s } else { s * 0.001 });
            }
        }
        v
    }

    /// A6: 8-channel interface, speech on channel 5 → Auto follows channel 5 within 3 s.
    #[test]
    fn auto_follows_live_channel_within_3s() {
        let rate = 48_000;
        let mut sel = ChannelSelector::new(8, rate, ChannelMode::Auto);
        let mut out = Vec::new();
        assert_eq!(sel.following(), Some(1));
        let data = interleave(8, 3.0, rate, 4);
        let mut switched_at = None;
        for (i, chunk) in data.chunks(8 * 480).enumerate() {
            sel.process(chunk, &mut out);
            if switched_at.is_none() && sel.following() == Some(5) {
                switched_at = Some(i * 10);
            }
        }
        let ms = switched_at.expect("never switched");
        assert!(ms <= 3_000, "switched after {ms} ms");
        assert!(ms >= 1_900, "switched too early: {ms} ms");
    }

    #[test]
    fn auto_ignores_short_bursts() {
        let rate = 16_000;
        let mut sel = ChannelSelector::new(2, rate, ChannelMode::Auto);
        let mut out = Vec::new();
        // 1 s louder on channel 2, then back to channel 1.
        sel.process(&interleave(2, 1.0, rate, 1), &mut out);
        sel.process(&interleave(2, 3.0, rate, 0), &mut out);
        assert_eq!(sel.following(), Some(1));
    }

    #[test]
    fn mix_and_fixed() {
        let mut sel = ChannelSelector::new(2, 16_000, ChannelMode::Mix);
        let mut out = Vec::new();
        sel.process(&[1.0, 0.0, 0.5, 0.5], &mut out);
        assert_eq!(out, vec![0.5, 0.5]);
        assert_eq!(sel.following(), None);
        sel.set_mode(ChannelMode::Fixed(2));
        out.clear();
        sel.process(&[1.0, 0.25, 0.5, 0.75], &mut out);
        assert_eq!(out, vec![0.25, 0.75]);
        assert_eq!(sel.following(), Some(2));
        sel.set_mode(ChannelMode::Fixed(9));
        assert_eq!(sel.following(), Some(1));
    }

    #[test]
    fn mono_passthrough() {
        let mut sel = ChannelSelector::new(1, 16_000, ChannelMode::Auto);
        let mut out = Vec::new();
        sel.process(&[0.1, 0.2], &mut out);
        assert_eq!(out, vec![0.1, 0.2]);
        assert_eq!(sel.following(), None);
    }
}
