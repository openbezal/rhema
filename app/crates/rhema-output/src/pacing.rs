//! Exact-cadence pacing (OUT-31/32) behind an injectable clock, so cadence, stall recovery and
//! "no catch-up burst" are testable deterministically.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::frame::Frame;
use crate::slot::LatestSlot;

/// Monotonic time source for a paced thread.
pub trait Clock: Send + 'static {
    fn now(&self) -> Instant;
    /// Sleep until `t` (returns immediately if `t` has passed).
    fn sleep_until(&mut self, t: Instant);
    /// Wait for a new frame until about `t`, where being a little late does not matter.
    fn wait_take(&mut self, slot: &LatestSlot, t: Instant) -> Option<Arc<Frame>> {
        self.sleep_until(t);
        slot.take()
    }
}

/// Real clock: sleep until shortly before the deadline, then spin the rest (spike S2), so a
/// 60 fps deadline is met despite OS sleep granularity. The spin window starts at `spin` and
/// widens while sleeps return late (a loaded machine), up to half a 60 fps period.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    /// The smallest spin window.
    pub spin: Duration,
    /// How early to wake, learned from how late recent sleeps returned.
    margin: Duration,
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock::new(Duration::from_micros(1500))
    }
}

impl SystemClock {
    pub fn new(spin: Duration) -> Self {
        SystemClock { spin, margin: spin }
    }

    /// The widest spin window: half a 60 fps period, so a stalled scheduler cannot make a
    /// sender thread burn a whole core.
    const MAX_MARGIN: Duration = Duration::from_millis(8);

    /// The current spin window.
    pub fn margin(&self) -> Duration {
        self.margin.max(self.spin)
    }

    /// `sleep_until` over an injectable clock and sleeper.
    fn sleep_until_with(&mut self, t: Instant, now: impl Fn() -> Instant, sleep: impl FnOnce(Duration)) {
        let start = now();
        if t <= start {
            return;
        }
        let left = t - start;
        let margin = self.margin();
        if left > margin {
            let wake = t - margin;
            sleep(left - margin);
            // A busy machine returns from sleep late, often by more than the minimum spin
            // window. Cover what was just seen with headroom at once; shrink back slowly.
            let overslept = now().saturating_duration_since(wake);
            let wanted = (overslept + overslept / 2).clamp(self.spin, Self::MAX_MARGIN);
            self.margin = if wanted >= margin { wanted } else { margin - (margin - wanted) / 16 };
            if self.margin - self.spin < Duration::from_micros(20) {
                self.margin = self.spin;
            }
        }
        while now() < t {
            std::hint::spin_loop();
        }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep_until(&mut self, t: Instant) {
        self.sleep_until_with(t, Instant::now, std::thread::sleep);
    }
    /// Never spins, and wakes at once for a frame or when the slot closes.
    fn wait_take(&mut self, slot: &LatestSlot, t: Instant) -> Option<Arc<Frame>> {
        slot.wait_take(t)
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
        // On a busy machine any one wake-up can be late, so the best of many must be on time.
        // Waking early is wrong however busy the machine is.
        let mut c = SystemClock::default();
        let mut best = Duration::MAX;
        for _ in 0..200 {
            let t = Instant::now() + Duration::from_millis(5);
            c.sleep_until(t);
            let late = Instant::now().checked_duration_since(t).expect("never wakes early");
            best = best.min(late);
            if best < Duration::from_millis(1) {
                return;
            }
        }
        panic!("never on time: at best {best:?} late");
    }

    /// A busy machine returns from `sleep` milliseconds late (2–4 ms was typical, 10 ms seen,
    /// on a loaded Mac). With a fixed 1.5 ms spin window every such frame went out late and the
    /// next one early: several ms of cadence jitter on air. The clock must learn how late its
    /// sleeps return and wake early enough to spin up to the deadline.
    #[test]
    fn system_clock_learns_how_late_its_sleeps_return() {
        use std::cell::Cell;
        let oversleep = Duration::from_millis(3);
        let time = Cell::new(Instant::now());
        let now = || {
            time.set(time.get() + Duration::from_micros(5)); // reading the clock takes time
            time.get()
        };
        let sleep = |d: Duration| time.set(time.get() + d + oversleep);
        let mut c = SystemClock::default();
        let period = Duration::from_nanos(16_666_667);
        let mut deadline = time.get();
        let mut late = Vec::new();
        for _ in 0..20 {
            deadline += period;
            c.sleep_until_with(deadline, now, sleep);
            late.push(time.get().saturating_duration_since(deadline));
        }
        assert!(late[0] > Duration::from_millis(1), "the first sleep is caught out: {:?}", late[0]);
        for (i, l) in late.iter().enumerate().skip(1) {
            assert!(*l < Duration::from_micros(100), "frame {i} went out {l:?} late");
        }
        // Once sleeps are punctual again the spin window shrinks back, so no CPU is wasted.
        let punctual = |d: Duration| time.set(time.get() + d);
        for _ in 0..600 {
            deadline += period;
            c.sleep_until_with(deadline, now, punctual);
        }
        assert_eq!(c.margin(), c.spin, "back to the minimum spin window");
    }
}
