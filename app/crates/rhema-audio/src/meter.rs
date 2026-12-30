//! Level meter (STT-13, STT-14): RMS and peak in dBFS, published at a fixed 15 Hz by time.

use std::time::{Duration, Instant};

use crate::Frame;

/// Publish period: 15 Hz.
pub const METER_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 15);
/// How long the peak hold lasts.
pub const PEAK_HOLD: Duration = Duration::from_secs(1);
/// Clip indicator threshold (dBFS).
pub const CLIP_DBFS: f32 = -1.0;
/// Without frames for this long the meter reads "no signal" rather than the last value.
pub const NO_SIGNAL_AFTER: Duration = Duration::from_millis(250);
/// Floor used for digital silence instead of −∞.
pub const FLOOR_DBFS: f32 = -120.0;

/// One meter reading (§4.7). `channel` is the 1-based channel being followed, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioLevel {
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub peak_hold_dbfs: f32,
    pub clipped: bool,
    pub channel: Option<u16>,
}

/// What the meter shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeterReading {
    Level(AudioLevel),
    /// Capture stopped or the device delivers nothing (STT-14): never the last value.
    NoSignal,
}

/// Accumulates frames and produces readings on a fixed time grid.
#[derive(Debug, Clone)]
pub struct LevelMeter {
    sum_sq: f64,
    count: u64,
    peak: f32,
    hold: f32,
    hold_at: Option<Instant>,
    last_frame_at: Option<Instant>,
    last: Option<AudioLevel>,
    next_due: Option<Instant>,
}

impl Default for LevelMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl LevelMeter {
    pub fn new() -> Self {
        Self {
            sum_sq: 0.0,
            count: 0,
            peak: 0.0,
            hold: FLOOR_DBFS,
            hold_at: None,
            last_frame_at: None,
            last: None,
            next_due: None,
        }
    }

    /// Adds a frame received at `now`.
    pub fn push(&mut self, frame: &Frame, now: Instant) {
        for s in frame.samples {
            let v = f64::from(s) / 32_768.0;
            self.sum_sq += v * v;
            self.peak = self.peak.max(v.abs() as f32);
        }
        self.count += frame.samples.len() as u64;
        self.last_frame_at = Some(now);
    }

    /// Forgets the signal (capture stopped or device lost).
    pub fn reset(&mut self) {
        *self = Self {
            next_due: self.next_due,
            ..Self::new()
        };
    }

    /// Returns a reading when the next 15 Hz tick is due at `now`. Ticks are on a fixed grid;
    /// a late poll yields one reading, not a burst.
    pub fn poll(&mut self, now: Instant, channel: Option<u16>) -> Option<MeterReading> {
        let due = *self.next_due.get_or_insert(now);
        if now < due {
            return None;
        }
        let mut next = due + METER_PERIOD;
        if next <= now {
            next = now + METER_PERIOD;
        }
        self.next_due = Some(next);
        Some(self.reading(now, channel))
    }

    fn reading(&mut self, now: Instant, channel: Option<u16>) -> MeterReading {
        let fresh = self
            .last_frame_at
            .is_some_and(|t| now.saturating_duration_since(t) <= NO_SIGNAL_AFTER);
        if !fresh {
            self.last = None;
            self.sum_sq = 0.0;
            self.count = 0;
            self.peak = 0.0;
            return MeterReading::NoSignal;
        }
        if self.count == 0 {
            // A callback longer than one tick: repeat the last value rather than flicker.
            return self
                .last
                .map_or(MeterReading::NoSignal, MeterReading::Level);
        }
        let rms = to_dbfs((self.sum_sq / self.count as f64).sqrt() as f32);
        let peak = to_dbfs(self.peak);
        let hold_expired = self
            .hold_at
            .is_none_or(|t| now.saturating_duration_since(t) >= PEAK_HOLD);
        if peak >= self.hold || hold_expired {
            self.hold = peak;
            self.hold_at = Some(now);
        }
        let level = AudioLevel {
            rms_dbfs: rms,
            peak_dbfs: peak,
            peak_hold_dbfs: self.hold,
            clipped: self.hold >= CLIP_DBFS,
            channel,
        };
        self.sum_sq = 0.0;
        self.count = 0;
        self.peak = 0.0;
        self.last = Some(level);
        MeterReading::Level(level)
    }
}

/// Linear amplitude (1.0 = full scale) → dBFS, floored at [`FLOOR_DBFS`].
pub fn to_dbfs(amplitude: f32) -> f32 {
    if amplitude <= 0.0 {
        FLOOR_DBFS
    } else {
        (20.0 * amplitude.log10()).max(FLOOR_DBFS)
    }
}

/// RMS of one frame in dBFS.
pub fn frame_rms_dbfs(frame: &Frame) -> f32 {
    let sum: f64 = frame
        .samples
        .iter()
        .map(|s| (f64::from(*s) / 32_768.0).powi(2))
        .sum();
    to_dbfs((sum / frame.samples.len() as f64).sqrt() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME_SAMPLES;

    fn frame(v: i16) -> Frame {
        Frame {
            seq: 0,
            samples: [v; FRAME_SAMPLES],
            digital_silence: v == 0,
        }
    }

    #[test]
    fn publishes_at_15hz_by_time_not_frames() {
        let t0 = Instant::now();
        let mut m = LevelMeter::new();
        let mut readings = 0;
        // 2 s of 20 ms frames, polled every 5 ms.
        for ms in (0..2_000).step_by(5) {
            let now = t0 + Duration::from_millis(ms);
            if ms % 20 == 0 {
                m.push(&frame(1_000), now);
            }
            if m.poll(now, None).is_some() {
                readings += 1;
            }
        }
        assert!((29..=31).contains(&readings), "{readings} readings in 2 s");
    }

    #[test]
    fn levels_and_clip() {
        let t0 = Instant::now();
        let mut m = LevelMeter::new();
        m.push(&frame(16_384), t0);
        let Some(MeterReading::Level(l)) = m.poll(t0, Some(2)) else {
            panic!("no level")
        };
        assert!((l.rms_dbfs - -6.02).abs() < 0.05);
        assert!((l.peak_dbfs - -6.02).abs() < 0.05);
        assert!(!l.clipped);
        assert_eq!(l.channel, Some(2));
        let t1 = t0 + METER_PERIOD;
        m.push(&frame(i16::MAX), t1);
        let Some(MeterReading::Level(l)) = m.poll(t1, None) else {
            panic!()
        };
        assert!(l.clipped);
    }

    #[test]
    fn peak_hold_lasts_one_second() {
        let t0 = Instant::now();
        let mut m = LevelMeter::new();
        m.push(&frame(20_000), t0);
        m.poll(t0, None);
        let mut t = t0;
        let mut last_hold = 0.0;
        for _ in 0..10 {
            t += METER_PERIOD;
            m.push(&frame(100), t);
            if let Some(MeterReading::Level(l)) = m.poll(t, None) {
                last_hold = l.peak_hold_dbfs;
            }
        }
        assert!(last_hold > -5.0, "hold dropped early: {last_hold}");
        for _ in 0..10 {
            t += METER_PERIOD;
            m.push(&frame(100), t);
            if let Some(MeterReading::Level(l)) = m.poll(t, None) {
                last_hold = l.peak_hold_dbfs;
            }
        }
        assert!(last_hold < -40.0, "hold never released: {last_hold}");
    }

    #[test]
    fn no_signal_when_frames_stop() {
        let t0 = Instant::now();
        let mut m = LevelMeter::new();
        assert_eq!(m.poll(t0, None), Some(MeterReading::NoSignal));
        m.push(&frame(1_000), t0);
        assert!(matches!(
            m.poll(t0 + METER_PERIOD, None),
            Some(MeterReading::Level(_))
        ));
        assert_eq!(
            m.poll(t0 + Duration::from_millis(500), None),
            Some(MeterReading::NoSignal)
        );
        m.push(&frame(1_000), t0 + Duration::from_millis(600));
        m.reset();
        assert_eq!(
            m.poll(t0 + Duration::from_millis(700), None),
            Some(MeterReading::NoSignal)
        );
    }

    #[test]
    fn dbfs_floor() {
        assert_eq!(to_dbfs(0.0), FLOOR_DBFS);
        assert_eq!(frame_rms_dbfs(&frame(0)), FLOOR_DBFS);
        assert!((to_dbfs(1.0)).abs() < 1e-6);
    }
}
