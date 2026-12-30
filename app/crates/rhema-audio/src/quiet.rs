//! Quiet-mic warnings (STT-15): "sending silence" (exact digital zeros) is a separate state
//! from "very quiet" (low but real signal). All constants are in ms over 20 ms frames.

use crate::meter::to_dbfs;
use crate::{FRAME_MS, Frame};

/// Every sample exactly 0 for this long → "sending silence".
pub const SILENCE_AFTER_MS: u32 = 2_000;
/// RMS below [`QUIET_DBFS`] for this long, while transcribing → "very quiet".
pub const QUIET_AFTER_MS: u32 = 15_000;
pub const QUIET_DBFS: f32 = -55.0;
/// Both warnings clear after this much normal signal.
pub const CLEAR_AFTER_MS: u32 = 1_000;
/// "Too quiet" is judged on RMS over blocks of this length, so speech pauses do not reset it.
const QUIET_BLOCK_MS: u32 = 1_000;

/// A warning turning on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietChange {
    SendingSilence(bool),
    TooQuiet(bool),
}

/// Tracks both warnings from the frame stream.
#[derive(Debug, Clone, Default)]
pub struct QuietDetector {
    transcribing: bool,
    silence: bool,
    zero_ms: u32,
    nonzero_ms: u32,
    quiet: bool,
    block_ms: u32,
    block_sum_sq: f64,
    block_count: u64,
    quiet_ms: u32,
    loud_ms: u32,
}

impl QuietDetector {
    pub fn new(transcribing: bool) -> Self {
        Self {
            transcribing,
            ..Self::default()
        }
    }

    pub fn sending_silence(&self) -> bool {
        self.silence
    }

    pub fn too_quiet(&self) -> bool {
        self.quiet
    }

    /// "Too quiet" only runs while transcription is running. Turning it off clears the warning.
    pub fn set_transcribing(&mut self, on: bool) -> Option<QuietChange> {
        self.transcribing = on;
        if !on {
            self.quiet_ms = 0;
            self.loud_ms = 0;
            if self.quiet {
                self.quiet = false;
                return Some(QuietChange::TooQuiet(false));
            }
        }
        None
    }

    /// Clears both warnings without announcing (capture stopped or device switched).
    pub fn reset(&mut self) {
        *self = Self::new(self.transcribing);
    }

    /// Feeds one 20 ms frame; returns warnings that changed.
    pub fn push(&mut self, frame: &Frame) -> Vec<QuietChange> {
        let mut changes = Vec::new();
        let zero = frame.digital_silence && frame.samples.iter().all(|s| *s == 0);
        if zero {
            self.zero_ms = self.zero_ms.saturating_add(FRAME_MS);
            self.nonzero_ms = 0;
            if !self.silence && self.zero_ms >= SILENCE_AFTER_MS {
                self.silence = true;
                changes.push(QuietChange::SendingSilence(true));
            }
        } else {
            self.nonzero_ms = self.nonzero_ms.saturating_add(FRAME_MS);
            self.zero_ms = 0;
            if self.silence && self.nonzero_ms >= CLEAR_AFTER_MS {
                self.silence = false;
                changes.push(QuietChange::SendingSilence(false));
            }
        }

        for s in frame.samples {
            let v = f64::from(s) / 32_768.0;
            self.block_sum_sq += v * v;
        }
        self.block_count += frame.samples.len() as u64;
        self.block_ms += FRAME_MS;
        if self.block_ms >= QUIET_BLOCK_MS {
            let rms = to_dbfs((self.block_sum_sq / self.block_count as f64).sqrt() as f32);
            self.block_ms = 0;
            self.block_sum_sq = 0.0;
            self.block_count = 0;
            // Digital silence has its own warning; it never also reads as "very quiet".
            if self.transcribing && !self.silence {
                if rms < QUIET_DBFS {
                    self.quiet_ms = self.quiet_ms.saturating_add(QUIET_BLOCK_MS);
                    self.loud_ms = 0;
                    if !self.quiet && self.quiet_ms >= QUIET_AFTER_MS {
                        self.quiet = true;
                        changes.push(QuietChange::TooQuiet(true));
                    }
                } else {
                    self.loud_ms = self.loud_ms.saturating_add(QUIET_BLOCK_MS);
                    self.quiet_ms = 0;
                    if self.quiet && self.loud_ms >= CLEAR_AFTER_MS {
                        self.quiet = false;
                        changes.push(QuietChange::TooQuiet(false));
                    }
                }
            } else {
                self.quiet_ms = 0;
                if self.quiet {
                    self.quiet = false;
                    changes.push(QuietChange::TooQuiet(false));
                }
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME_SAMPLES;

    fn zeros() -> Frame {
        Frame {
            seq: 0,
            samples: [0; FRAME_SAMPLES],
            digital_silence: true,
        }
    }

    fn level(v: i16) -> Frame {
        let mut samples = [0i16; FRAME_SAMPLES];
        for (i, s) in samples.iter_mut().enumerate() {
            *s = if i % 2 == 0 { v } else { -v };
        }
        Frame {
            seq: 0,
            samples,
            digital_silence: false,
        }
    }

    fn feed(d: &mut QuietDetector, f: &Frame, ms: u32) -> Vec<QuietChange> {
        (0..ms / FRAME_MS).flat_map(|_| d.push(f)).collect()
    }

    #[test]
    fn digital_silence_after_2s_and_clears_after_1s() {
        let mut d = QuietDetector::new(true);
        assert!(feed(&mut d, &zeros(), 1_980).is_empty());
        assert_eq!(
            feed(&mut d, &zeros(), 20),
            vec![QuietChange::SendingSilence(true)]
        );
        assert!(d.sending_silence());
        assert!(!d.too_quiet());
        assert!(feed(&mut d, &level(3_000), 980).is_empty());
        assert_eq!(
            feed(&mut d, &level(3_000), 20),
            vec![QuietChange::SendingSilence(false)]
        );
    }

    #[test]
    fn digital_silence_is_not_too_quiet() {
        let mut d = QuietDetector::new(true);
        let changes = feed(&mut d, &zeros(), 30_000);
        assert_eq!(changes, vec![QuietChange::SendingSilence(true)]);
    }

    #[test]
    fn very_quiet_is_not_silence() {
        // −66 dBFS of real signal: quiet, never "sending silence".
        let mut d = QuietDetector::new(true);
        let changes = feed(&mut d, &level(16), 16_000);
        assert_eq!(changes, vec![QuietChange::TooQuiet(true)]);
        assert!(!d.sending_silence());
        let changes = feed(&mut d, &level(3_000), 1_000);
        assert_eq!(changes, vec![QuietChange::TooQuiet(false)]);
    }

    #[test]
    fn too_quiet_needs_15s_and_transcription() {
        let mut d = QuietDetector::new(false);
        assert!(feed(&mut d, &level(16), 30_000).is_empty());
        d.set_transcribing(true);
        assert!(feed(&mut d, &level(16), 14_000).is_empty());
        assert_eq!(
            feed(&mut d, &level(16), 1_000),
            vec![QuietChange::TooQuiet(true)]
        );
        assert_eq!(
            d.set_transcribing(false),
            Some(QuietChange::TooQuiet(false))
        );
    }

    #[test]
    fn a_loud_moment_resets_the_quiet_count() {
        let mut d = QuietDetector::new(true);
        feed(&mut d, &level(16), 10_000);
        feed(&mut d, &level(3_000), 1_000);
        assert!(feed(&mut d, &level(16), 10_000).is_empty());
    }
}
