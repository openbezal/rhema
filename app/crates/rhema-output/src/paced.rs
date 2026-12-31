//! Paced per-output sender threads (OUT-30..35): one thread per output (`rhema-ndi-<id>`), one
//! latest-frame slot, one cached frame it repeats at an exact integer rate. No lock is shared
//! between senders on the send path; the SDK call runs with no lock held.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rhema_ndi::FrameRate;

use crate::frame::Frame;
use crate::pacing::{Clock, Pacer, SystemClock};
use crate::sink::{ST_LIVE, ST_OPENING, ST_STOPPED, Sink, SinkCore, SinkSnapshot, SinkState};
use crate::slot::Offer;

/// A transport a paced thread sends to (an NDI sender, or a fake in tests).
pub trait VideoOut: Send {
    /// Send one frame synchronously.
    fn send(&mut self, frame: &Frame) -> Result<(), String>;
    /// Connected receivers, if the transport knows.
    fn connections(&mut self) -> Option<u32> {
        None
    }
}

/// Builds the transport on the sender thread (so SDK create/destroy never run on the caller's
/// thread or under the registry lock).
pub type OutFactory = Box<dyn FnOnce() -> Result<Box<dyn VideoOut>, String> + Send>;

/// The `Sink` side of a paced output.
pub struct PacedSink {
    rate: FrameRate,
    core: Arc<SinkCore>,
    stop: Arc<AtomicBool>,
}

impl Sink for PacedSink {
    fn submit(&self, frame: Arc<Frame>) -> Offer {
        self.core.slot.offer(frame)
    }
    fn state(&self) -> SinkState {
        self.core.state()
    }
    fn snapshot(&self) -> SinkSnapshot {
        self.core.snapshot()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn gap(&self) -> Duration {
        Duration::from_nanos(self.rate.period_ns())
    }
    fn stop(&self) {
        self.stop.store(true, Relaxed);
        self.core.slot.close();
    }
}

/// Spawn a paced sender thread. `still_current` is checked after the transport is created: if
/// a newer stop/start happened meanwhile, the new transport is destroyed and the thread exits
/// (OUT-35 "a creation that completes after a newer stop/start is discarded").
pub fn spawn(
    thread_name: String,
    rate: FrameRate,
    factory: OutFactory,
    still_current: Box<dyn Fn() -> bool + Send>,
) -> std::io::Result<(Arc<PacedSink>, JoinHandle<()>)> {
    let core = Arc::new(SinkCore::new());
    let stop = Arc::new(AtomicBool::new(false));
    let sink = Arc::new(PacedSink { rate, core: core.clone(), stop: stop.clone() });
    let handle = std::thread::Builder::new().name(thread_name).spawn(move || {
        rhema_ndi::thread_qos::raise_current_thread();
        core.state.store(ST_OPENING, Relaxed);
        let run = catch_unwind(AssertUnwindSafe(|| {
            let mut out = match factory() {
                Ok(o) => o,
                Err(e) => return core.fail(e),
            };
            // Checked after creating: if this output was stopped or restarted meanwhile, the
            // transport is destroyed before anyone creates the replacement.
            if still_current() && !stop.load(Relaxed) {
                core.state.store(ST_LIVE, Relaxed);
                run(&core, &stop, out.as_mut(), rate, &mut SystemClock::default(), None);
            }
            drop(out);
            core.state.store(ST_STOPPED, Relaxed);
        }));
        if run.is_err() {
            core.fail("The output stopped unexpectedly.");
        }
    })?;
    Ok((sink, handle))
}

/// Failed sends in a row before the output counts as broken: one lost frame is not news.
const FAILURES: u32 = 3;

/// The sender loop. Waits (condvar) while it has nothing to send; once it has a frame it sends
/// at every tick, replacing the cached frame with the newest pending one, repeating otherwise.
pub fn run<C: Clock>(core: &SinkCore, stop: &AtomicBool, out: &mut dyn VideoOut, rate: FrameRate, clock: &mut C, max_sends: Option<u64>) {
    let period = Duration::from_nanos(rate.period_ns());
    let mut cached: Option<Arc<Frame>> = None;
    let mut fresh = false;
    let mut pacer = Pacer::new(period, clock.now());
    let mut next_poll = clock.now();
    let mut sends = 0u64;
    let mut failures = 0u32;
    while !stop.load(Relaxed) && max_sends.is_none_or(|m| sends < m) {
        if cached.is_none() {
            // Idle: a new frame is sent immediately when it arrives.
            match core.slot.wait_take(Instant::now() + Duration::from_millis(50)) {
                Some(f) => {
                    cached = Some(f);
                    fresh = true;
                    pacer = Pacer::new(period, clock.now());
                }
                None => continue,
            }
        }
        clock.sleep_until(pacer.deadline());
        if stop.load(Relaxed) {
            break;
        }
        if let Some(f) = core.slot.take() {
            cached = Some(f);
            fresh = true;
        }
        let Some(frame) = cached.as_ref() else { continue };
        let t = Instant::now();
        let result = out.send(frame);
        core.last_send_us.store(t.elapsed().as_micros() as u64, Relaxed);
        match result {
            Ok(()) => {
                if fresh {
                    core.sent.fetch_add(1, Relaxed);
                } else {
                    core.repeated.fetch_add(1, Relaxed);
                }
                fresh = false;
                if failures > 0 {
                    failures = 0;
                    core.recover();
                }
            }
            Err(e) => {
                failures += 1;
                if failures >= FAILURES {
                    core.fail(e);
                } else {
                    core.slot.set_error(Some(e));
                }
            }
        }
        sends += 1;
        let now = clock.now();
        if now >= next_poll {
            if let Some(n) = out.connections() {
                core.connections.store(n as u64, Relaxed);
            }
            next_poll = now + Duration::from_secs(1);
        }
        pacer.advance(now);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::frame::FrameRev;
    use crate::pacing::FakeClock;
    use crate::slot::tests::frame;

    /// Records (virtual send time, rev); optionally stalls the clock on one send.
    struct FakeOut {
        clock: Arc<Mutex<FakeClock>>,
        log: Vec<(Instant, FrameRev)>,
        stall_at: Option<(usize, Duration)>,
        feed: Vec<(usize, u64)>,
        core: Arc<SinkCore>,
    }

    impl VideoOut for FakeOut {
        fn send(&mut self, f: &Frame) -> Result<(), String> {
            let n = self.log.len();
            let now = self.clock.lock().unwrap().now();
            self.log.push((now, f.rev));
            if let Some((at, d)) = self.stall_at
                && at == n
            {
                self.clock.lock().unwrap().advance(d);
            }
            for &(at, rev) in &self.feed {
                if at == n {
                    self.core.slot.offer(frame(rev));
                }
            }
            Ok(())
        }
    }

    /// A clock handle shared with the fake transport.
    struct Shared(Arc<Mutex<FakeClock>>);
    impl Clock for Shared {
        fn now(&self) -> Instant {
            self.0.lock().unwrap().now()
        }
        fn sleep_until(&mut self, t: Instant) {
            self.0.lock().unwrap().sleep_until(t)
        }
    }

    fn drive(rate: FrameRate, sends: u64, stall_at: Option<(usize, Duration)>, feed: Vec<(usize, u64)>) -> (Vec<(Instant, FrameRev)>, Arc<SinkCore>) {
        let core = Arc::new(SinkCore::new());
        core.slot.offer(frame(1));
        let clock = Arc::new(Mutex::new(FakeClock::new(Instant::now())));
        let mut out = FakeOut { clock: clock.clone(), log: Vec::new(), stall_at, feed, core: core.clone() };
        let stop = AtomicBool::new(false);
        run(&core, &stop, &mut out, rate, &mut Shared(clock), Some(sends));
        (out.log, core)
    }

    #[test]
    fn exact_cadence_for_every_rate() {
        for rate in FrameRate::ALL {
            let (log, core) = drive(rate, 50, None, vec![]);
            let period = Duration::from_nanos(rate.period_ns());
            for w in log.windows(2) {
                assert_eq!(w[1].0 - w[0].0, period, "{rate:?}");
            }
            assert_eq!(core.sent.load(Relaxed), 1);
            assert_eq!(core.repeated.load(Relaxed), 49, "the cached frame is the keepalive");
        }
    }

    #[test]
    fn no_catch_up_burst_after_a_2s_stall() {
        let (log, _) = drive(FrameRate::Fps30, 40, Some((10, Duration::from_secs(2))), vec![]);
        let period = Duration::from_nanos(FrameRate::Fps30.period_ns());
        for w in log.windows(2) {
            assert!(w[1].0 - w[0].0 >= period, "sent faster than one period after the stall");
        }
        assert!(log[11].0 - log[10].0 >= Duration::from_secs(2));
        assert_eq!(log[12].0 - log[11].0, period);
    }

    #[test]
    fn newest_frame_wins_at_the_next_tick() {
        // While send #3 runs, revs 2..=9 arrive; the next tick sends 9 and never 2..8.
        let feed = (2..=9).map(|r| (3usize, r)).collect();
        let (log, core) = drive(FrameRate::Fps60, 8, None, feed);
        let revs: Vec<u64> = log.iter().map(|(_, r)| r.0).collect();
        assert_eq!(revs, vec![1, 1, 1, 1, 9, 9, 9, 9]);
        assert_eq!(core.slot.counters.coalesced.load(Relaxed), 7);
        assert_eq!(core.sent.load(Relaxed), 2);
    }

    #[test]
    fn stale_frames_never_reach_the_transport() {
        let feed = vec![(1, 5), (2, 3), (3, 5)];
        let (log, core) = drive(FrameRate::Fps30, 6, None, feed);
        let revs: Vec<u64> = log.iter().map(|(_, r)| r.0).collect();
        assert_eq!(revs, vec![1, 1, 5, 5, 5, 5]);
        assert_eq!(core.slot.counters.rejected.load(Relaxed), 1);
        assert_eq!(core.slot.counters.duplicates.load(Relaxed), 1);
    }

    struct Blocking(Duration, Arc<std::sync::atomic::AtomicU64>);
    impl VideoOut for Blocking {
        fn send(&mut self, _f: &Frame) -> Result<(), String> {
            std::thread::sleep(self.0);
            self.1.fetch_add(1, Relaxed);
            Ok(())
        }
    }

    #[test]
    fn a_blocked_sender_does_not_delay_another() {
        // OUT-34: one transport blocks for 1 s per send; the other keeps its cadence.
        let slow_n = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let fast_n = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (s1, n1) = (Duration::from_secs(1), slow_n.clone());
        let (slow, h1) = spawn("slow".into(), FrameRate::Fps30, Box::new(move || Ok(Box::new(Blocking(s1, n1)) as Box<dyn VideoOut>)), Box::new(|| true)).unwrap();
        let n2 = fast_n.clone();
        let (fast, h2) = spawn("fast".into(), FrameRate::Fps30, Box::new(move || Ok(Box::new(Blocking(Duration::ZERO, n2)) as Box<dyn VideoOut>)), Box::new(|| true)).unwrap();
        slow.submit(frame(1));
        fast.submit(frame(1));
        let t = Instant::now();
        std::thread::sleep(Duration::from_millis(600));
        // Submitting to the blocked sink returns at once.
        let s = Instant::now();
        assert_eq!(slow.submit(frame(2)), Offer::Accepted);
        assert!(s.elapsed() < Duration::from_millis(5));
        let fast_sent = fast_n.load(Relaxed);
        let expect = (t.elapsed().as_secs_f64() * 30.0) as u64;
        assert!(fast_sent + 3 >= expect, "fast sender kept cadence: {fast_sent} of ~{expect}");
        slow.stop();
        fast.stop();
        h2.join().unwrap();
        h1.join().unwrap();
        assert!(slow_n.load(Relaxed) <= 2);
    }

    #[test]
    fn creation_after_a_newer_stop_is_discarded() {
        let created = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let c2 = created.clone();
        let (sink, h) = spawn(
            "late".into(),
            FrameRate::Fps30,
            Box::new(move || {
                c2.store(true, Relaxed);
                Ok(Box::new(Blocking(Duration::ZERO, Arc::default())) as Box<dyn VideoOut>)
            }),
            Box::new(|| false), // a newer generation exists
        )
        .unwrap();
        h.join().unwrap();
        assert!(created.load(Relaxed));
        assert_eq!(sink.state(), SinkState::Stopped);
    }

    /// Fails while the flag is set, or panics.
    struct Flaky(Arc<AtomicBool>, Arc<AtomicBool>);
    impl VideoOut for Flaky {
        fn send(&mut self, _f: &Frame) -> Result<(), String> {
            assert!(!self.1.load(Relaxed), "injected panic");
            if self.0.load(Relaxed) { Err("network gone".into()) } else { Ok(()) }
        }
    }

    #[test]
    fn send_errors_are_shown_and_cleared_when_sending_works_again() {
        let (bad, die) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let (b, d) = (bad.clone(), die.clone());
        let (sink, h) = spawn("flaky".into(), FrameRate::Fps60, Box::new(move || Ok(Box::new(Flaky(b, d)) as Box<dyn VideoOut>)), Box::new(|| true)).unwrap();
        sink.submit(frame(1));
        let until = |want: SinkState| {
            let end = Instant::now() + Duration::from_secs(10);
            while sink.state() != want {
                assert!(Instant::now() < end, "stuck at {:?}", sink.state());
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(SinkState::Error("network gone".into()));
        bad.store(false, Relaxed);
        until(SinkState::Live);
        assert_eq!(sink.snapshot().last_error, None, "an old error does not linger");
        die.store(true, Relaxed);
        until(SinkState::Error("The output stopped unexpectedly.".into()));
        h.join().unwrap();
    }

    #[test]
    fn factory_error_is_reported() {
        let (sink, h) = spawn("bad".into(), FrameRate::Fps30, Box::new(|| Err("NDI runtime missing".into())), Box::new(|| true)).unwrap();
        h.join().unwrap();
        assert_eq!(sink.state(), SinkState::Error("NDI runtime missing".into()));
    }
}
