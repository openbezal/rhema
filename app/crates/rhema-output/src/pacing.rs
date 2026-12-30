//! Exact-cadence pacing (OUT-31/32) behind an injectable clock, so cadence, stall recovery and
//! "no catch-up burst" are testable deterministically.

use std::time::{Duration, Instant};

/// Monotonic time source for a paced thread.
pub trait Clock: Send + 'static {
    fn now(&self) -> Instant;
    /// Sleep until `t` (returns immediately if `t` has passed).
    fn sleep_until(&mut self, t: Instant);
}

/// Real clock: sleep until shortly before the deadline, then spin the rest (spike S2), so a
/// 60 fps deadline is met despite OS sleep granularity.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    pub spin: Duration,
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock { spin: Duration::from_micros(1500) }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep_until(&mut self, t: Instant) {
        let now = Instant::now();
        if t <= now {
            return;
        }
        let left = t - now;
        if left > self.spin {
            std::thread::sleep(left - self.spin);
        }
        while Instant::now() < t {
            std::hint::spin_loop();
        }
    }
}

/// Deadline bookkeeping: `deadline = max(deadline + period, now)` after each send, so a stall
/// never produces a burst of catch-up sends.
#[derive(Debug, Clone, Copy)]
pub struct Pacer {
    period: Duration,
    deadline: Instant,
}

impl Pacer {
    pub fn new(period: Duration, start: Instant) -> Self {
        Pacer { period, deadline: start }
    }
    pub fn period(&self) -> Duration {
        self.period
    }
    /// When the next send is due.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }
    /// Call after a send completed at `now`.
    pub fn advance(&mut self, now: Instant) {
        self.deadline = (self.deadline + self.period).max(now);
    }
}

/// A fake clock: `sleep_until` jumps time forward instantly; `stall` injects delays.
#[derive(Debug, Clone)]
pub struct FakeClock {
    now: Instant,
}

impl FakeClock {
    pub fn new(start: Instant) -> Self {
        FakeClock { now: start }
    }
    pub fn advance(&mut self, d: Duration) {
        self.now += d;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.now
    }
    fn sleep_until(&mut self, t: Instant) {
        if t > self.now {
            self.now = t;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_cadence_and_no_catch_up_after_stall() {
        let t0 = Instant::now();
        let period = Duration::from_nanos(33_333_333);
        let mut clock = FakeClock::new(t0);
        let mut p = Pacer::new(period, t0);
        let mut sends = Vec::new();
        for i in 0..40 {
            clock.sleep_until(p.deadline());
            sends.push(clock.now());
            if i == 10 {
                clock.advance(Duration::from_millis(500)); // the send blocked for 500 ms
            }
            p.advance(clock.now());
        }
        for w in sends.windows(2) {
            assert!(w[1] - w[0] >= period, "never faster than one period: {:?}", w[1] - w[0]);
        }
        // Before the stall: exact period.
        assert_eq!(sends[5] - sends[4], period);
        // After the stall: one late send, then exact period again (no burst).
        assert!(sends[11] - sends[10] >= Duration::from_millis(500));
        assert_eq!(sends[13] - sends[12], period);
    }

    #[test]
    fn system_clock_meets_a_short_deadline() {
        let mut c = SystemClock::default();
        let t = Instant::now() + Duration::from_millis(5);
        c.sleep_until(t);
        let late = Instant::now() - t;
        assert!(late < Duration::from_millis(3), "late by {late:?}");
    }
}
