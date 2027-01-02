//! Reconnect schedule (STT-25): first attempt immediate, then 0.5, 1, 2, 4, 8, 10 s (cap), each
//! with ±20 % jitter; the counter resets after a connection delivered Results and stayed up 30 s.

use std::time::Duration;

use crate::event::SttStatus;

/// Base delays in ms by attempt (1-based); the last entry is the cap.
const BASE_MS: [u64; 7] = [0, 500, 1_000, 2_000, 4_000, 8_000, 10_000];
/// From this attempt on, status reads "Offline. Retrying every 10 s".
pub const OFFLINE_FROM_ATTEMPT: u32 = 6;
pub const OFFLINE_RETRY_MS: u32 = 10_000;
const JITTER: f64 = 0.2;

/// Attempt counter plus jitter source. Seed it in tests for determinism.
#[derive(Debug, Clone)]
pub struct ReconnectPolicy {
    attempt: u32,
    rng: fastrand::Rng,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self::new(fastrand::Rng::new())
    }
}

impl ReconnectPolicy {
    pub fn new(rng: fastrand::Rng) -> Self {
        Self { attempt: 0, rng }
    }

    /// Attempts made since the last reset.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// Starts the next attempt: returns its number and how long to wait first.
    pub fn next_attempt(&mut self) -> (u32, Duration) {
        self.attempt = self.attempt.saturating_add(1);
        let base = base_delay(self.attempt);
        let factor = 1.0 - JITTER + 2.0 * JITTER * self.rng.f64();
        (
            self.attempt,
            Duration::from_millis((base.as_millis() as f64 * factor).round() as u64),
        )
    }

    /// A connection delivered Results and stayed up long enough.
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// Un-jittered delay before attempt `attempt` (1-based).
pub fn base_delay(attempt: u32) -> Duration {
    let i = (attempt.max(1) as usize - 1).min(BASE_MS.len() - 1);
    Duration::from_millis(BASE_MS[i])
}

/// The status shown while waiting for `attempt`.
pub fn status_for(attempt: u32, delay: Duration) -> SttStatus {
    if attempt >= OFFLINE_FROM_ATTEMPT {
        SttStatus::Offline {
            retry_every_ms: OFFLINE_RETRY_MS,
        }
    } else {
        SttStatus::Reconnecting {
            attempt,
            next_in_ms: delay.as_millis().min(u128::from(u32::MAX)) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_with_jitter_bounds() {
        let mut p = ReconnectPolicy::new(fastrand::Rng::with_seed(7));
        let expected = [
            0u64, 500, 1_000, 2_000, 4_000, 8_000, 10_000, 10_000, 10_000,
        ];
        for (i, base) in expected.iter().enumerate() {
            let (attempt, d) = p.next_attempt();
            assert_eq!(attempt, i as u32 + 1);
            let ms = d.as_millis() as u64;
            let lo = (*base as f64 * 0.8).floor() as u64;
            let hi = (*base as f64 * 1.2).ceil() as u64;
            assert!(
                (lo..=hi).contains(&ms),
                "attempt {attempt}: {ms} ms not in {lo}..={hi}"
            );
        }
        p.reset();
        assert_eq!(
            p.next_attempt(),
            (1, Duration::ZERO),
            "first attempt after reset is immediate"
        );
    }

    #[test]
    fn jitter_actually_varies() {
        let mut seen = std::collections::HashSet::new();
        for seed in 0..20 {
            let mut p = ReconnectPolicy::new(fastrand::Rng::with_seed(seed));
            p.next_attempt();
            seen.insert(p.next_attempt().1);
        }
        assert!(seen.len() > 5);
    }

    #[test]
    fn never_gives_up() {
        let mut p = ReconnectPolicy::new(fastrand::Rng::with_seed(1));
        for _ in 0..10_000 {
            p.next_attempt();
        }
        assert_eq!(p.attempt(), 10_000);
        assert!(p.next_attempt().1 <= Duration::from_secs(12));
    }

    #[test]
    fn status_switches_to_offline_at_attempt_six() {
        assert_eq!(
            status_for(5, Duration::from_millis(4_100)),
            SttStatus::Reconnecting {
                attempt: 5,
                next_in_ms: 4_100
            }
        );
        assert_eq!(
            status_for(6, Duration::from_secs(8)),
            SttStatus::Offline {
                retry_every_ms: 10_000
            }
        );
    }
}
