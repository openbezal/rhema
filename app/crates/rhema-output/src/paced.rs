//! Paced per-output sender threads (OUT-30..35): one thread per output (`rhema-ndi-<id>`), one
//! latest-frame slot, one cached frame it repeats at an exact integer rate. No lock is shared
//! between senders on the send path; the SDK call runs with no lock held.
//!
//! While the transport says that nobody receives, it rests: a picture a second, so that the
//! source stays on the network's lists, anything new at once, and a look for a receiver every
//! [`LOOK`]. Steps of a video or a fade are not sent for nobody.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rhema_ndi::FrameRate;

use crate::frame::{Frame, Motion};
use crate::pacing::{Clock, Pacer, SystemClock};
use crate::sink::{ST_LIVE, ST_OPENING, ST_STOPPED, Sink, SinkCore, SinkSnapshot, SinkState};
use crate::slot::Offer;

/// A transport a paced thread sends to (an NDI sender, or a fake in tests).
pub trait VideoOut: Send {
    /// Send one frame synchronously.
    fn send(&mut self, frame: &Frame) -> Result<(), String>;
    /// Connected receivers, if the transport knows. Asked often while there are none, so it must
    /// be cheap. With `Some(0)` the output rests; with `None` it never does.
    fn connections(&mut self) -> Option<u32> {
        None
    }
    /// Whether nothing at all is sent before the first receiver comes.
    fn waits_for_receiver(&self) -> bool {
        false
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
    /// A video need not move at full speed for nobody.
    fn full_rate(&self) -> bool {
        self.core.connections.load(Relaxed) != 0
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
/// (OUT-35 "a creation that completes after a newer stop/start is discarded"). `turned` is called
/// from the thread when the first receiver comes or the last one goes.
pub fn spawn(
    thread_name: String,
    rate: FrameRate,
    factory: OutFactory,
    still_current: Box<dyn Fn() -> bool + Send>,
    turned: Box<dyn Fn() + Send>,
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
                run(&core, &stop, out.as_mut(), rate, &mut SystemClock::default(), None, &*turned);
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

/// How often a resting output sends its picture.
const RESTING: Duration = Duration::from_secs(1);
/// How often a resting output looks for a receiver.
const LOOK: Duration = Duration::from_millis(100);

/// Ask the transport who receives. Returns whether nobody does.
fn nobody(core: &SinkCore, out: &mut dyn VideoOut, turned: &dyn Fn()) -> bool {
    let Some(n) = out.connections() else { return false };
    let before = core.connections.swap(n as u64, Relaxed);
    if (before == 0) != (n == 0) {
        turned();
    }
    n == 0
}

/// The sender loop. Waits (condvar) while it has nothing to send; once it has a frame it sends
/// at every tick, replacing the cached frame with the newest pending one, repeating otherwise.
/// Resting, it sends only what is new, a picture a second, and the newest one as soon as
/// somebody connects. A transport that asks for it gets nothing before its first receiver.
pub fn run<C: Clock>(core: &SinkCore, stop: &AtomicBool, out: &mut dyn VideoOut, rate: FrameRate, clock: &mut C, max_sends: Option<u64>, turned: &dyn Fn()) {
    let period = Duration::from_nanos(rate.period_ns());
    let mut cached: Option<Arc<Frame>> = None;
    let mut fresh = false;
    let mut pacer = Pacer::new(period, clock.now());
    let mut next_poll = clock.now();
    let mut sends = 0u64;
    let mut failures = 0u32;
    let mut resting = false;
    let mut sent_at = clock.now();
    let mut waiting = out.waits_for_receiver();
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
        if waiting {
            if nobody(core, out, turned) {
                let next = clock.now() + LOOK;
                if let Some(f) = clock.wait_take(&core.slot, next) {
                    cached = Some(f);
                }
                continue;
            }
            waiting = false;
            pacer = Pacer::new(period, clock.now());
        }
        if resting {
            if let Some(f) = clock.wait_take(&core.slot, next_poll.min(pacer.deadline())) {
                if f.motion == Motion::None {
                    // A transport may greet a receiver with the last picture it was given: that
                    // must never be the words from before a Clear.
                    pacer = Pacer::new(RESTING, pacer.deadline().min(sent_at + period));
                }
                cached = Some(f);
                fresh = true;
                continue;
            }
            let now = clock.now();
            if now >= next_poll && !stop.load(Relaxed) {
                next_poll = now + LOOK;
                if !nobody(core, out, turned) {
                    resting = false;
                    pacer = Pacer::new(period, now);
                }
            }
            if resting && now < pacer.deadline() {
                continue;
            }
        } else {
            clock.sleep_until(pacer.deadline());
        }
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
        sent_at = now;
        let mut rest = resting;
        if now >= next_poll {
            rest = nobody(core, out, turned);
            next_poll = now + if rest { LOOK } else { Duration::from_secs(1) };
        }
        // A transport that fails is tried at full rate, so that the operator soon knows.
        rest &= failures == 0;
        if rest != resting {
            resting = rest;
            pacer = Pacer::new(if rest { RESTING } else { period }, pacer.deadline());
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
        run(&core, &stop, &mut out, rate, &mut Shared(clock), Some(sends), &|| ());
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

    /// A transport whose receivers come and go at set times, at 30 a second. Records what
    /// [`FakeOut`] does, how often it was asked, and when the video's pace may change.
    struct Crowd {
        clock: Arc<Mutex<FakeClock>>,
        began: Instant,
        /// Receivers from each moment on; `None` = it cannot tell.
        here: Vec<(Duration, Option<u32>)>,
        log: Vec<(Duration, FrameRev)>,
        asked: u32,
        fails: bool,
        waits: bool,
    }

    impl Crowd {
        fn at(&self) -> Duration {
            self.clock.lock().unwrap().now() - self.began
        }
    }

    impl VideoOut for Crowd {
        fn send(&mut self, f: &Frame) -> Result<(), String> {
            self.log.push((self.at(), f.rev));
            if self.fails { Err("network gone".into()) } else { Ok(()) }
        }
        fn connections(&mut self) -> Option<u32> {
            self.asked += 1;
            let now = self.at();
            self.here.iter().rev().find(|(t, _)| *t <= now).and_then(|(_, n)| *n)
        }
        fn waits_for_receiver(&self) -> bool {
            self.waits
        }
    }

    /// Returns what was sent, and how often somebody came or everybody left.
    fn crowd(here: Vec<(Duration, Option<u32>)>, sends: u64, fails: bool) -> (Crowd, u32) {
        crowd_for(here, sends, fails, false)
    }

    fn crowd_for(here: Vec<(Duration, Option<u32>)>, sends: u64, fails: bool, waits: bool) -> (Crowd, u32) {
        let core = Arc::new(SinkCore::new());
        core.slot.offer(frame(1));
        let began = Instant::now();
        let clock = Arc::new(Mutex::new(FakeClock::new(began)));
        let mut out = Crowd { clock: clock.clone(), began, here, log: Vec::new(), asked: 0, fails, waits };
        let turns = std::cell::Cell::new(0);
        run(&core, &AtomicBool::new(false), &mut out, FrameRate::Fps30, &mut Shared(clock), Some(sends), &|| turns.set(turns.get() + 1));
        (out, turns.get())
    }

    const PERIOD: Duration = Duration::from_nanos(FrameRate::Fps30.period_ns());

    #[test]
    fn with_nobody_receiving_a_picture_goes_out_once_a_second() {
        let (out, turns) = crowd(vec![(Duration::ZERO, Some(0))], 11, false);
        assert_eq!(out.log[0].0, Duration::ZERO, "the first one at once");
        for w in out.log.windows(2) {
            assert_eq!(w[1].0 - w[0].0, RESTING);
        }
        assert!((95..=125).contains(&out.asked), "asked {} times in ten seconds", out.asked);
        assert_eq!(turns, 1);
    }

    #[test]
    fn a_transport_that_waits_sends_nothing_until_somebody_comes_and_then_at_full_speed() {
        let came = Duration::from_millis(3250);
        let (out, turns) = crowd_for(vec![(Duration::ZERO, Some(0)), (came, Some(1))], 50, false, true);
        assert!(out.log[0].0 >= came && out.log[0].0 - came <= LOOK, "the first one went at {:?}", out.log[0].0);
        assert!(out.log.windows(2).all(|w| w[1].0 - w[0].0 == PERIOD));
        assert_eq!(turns, 2);
        // One that left is rested as ever: it must not come back to old words.
        let (out, _) = crowd_for(vec![(Duration::ZERO, Some(1)), (came, Some(0))], 135, false, true);
        let end = &out.log[out.log.len() - 2..];
        assert_eq!(end[1].0 - end[0].0, RESTING);
    }

    #[test]
    fn full_speed_resumes_as_soon_as_somebody_connects() {
        let came = Duration::from_millis(3250);
        let left = Duration::from_secs(6);
        let (out, turns) = crowd(vec![(Duration::ZERO, Some(0)), (came, Some(1)), (left, Some(0))], 125, false);
        let first = out.log.iter().position(|f| f.0 >= came).unwrap();
        assert!(out.log[first].0 - came <= LOOK, "a picture at once, not {:?} later", out.log[first].0 - came);
        // Then exactly as ever, from the first one on, with no burst.
        let last = out.log.iter().rposition(|f| f.0 < left).unwrap();
        for w in out.log[first..=last].windows(2) {
            assert_eq!(w[1].0 - w[0].0, PERIOD);
        }
        assert!(last - first > 75);
        let end = out.log[out.log.len() - 2..].iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(end[1] - end[0], RESTING, "and rests again when they have gone");
        assert_eq!(turns, 3);
    }

    #[test]
    fn a_transport_that_cannot_tell_or_fails_is_never_rested() {
        for (here, fails) in [(None, false), (Some(0), true)] {
            let (out, _) = crowd(vec![(Duration::ZERO, here)], 100, fails);
            assert!(out.log.windows(2).all(|w| w[1].0 - w[0].0 == PERIOD), "{here:?}");
        }
    }

    /// Receivers as set from outside, in real time.
    struct Hall(Arc<std::sync::atomic::AtomicU32>, Arc<Mutex<Vec<(Instant, u64)>>>);
    impl VideoOut for Hall {
        fn send(&mut self, f: &Frame) -> Result<(), String> {
            self.1.lock().unwrap().push((Instant::now(), f.rev.0));
            Ok(())
        }
        fn connections(&mut self) -> Option<u32> {
            Some(self.0.load(Relaxed))
        }
    }

    #[test]
    fn a_resting_output_has_the_newest_picture_ready_keeps_no_old_one_and_stops_at_once() {
        let (here, log) = (Arc::<std::sync::atomic::AtomicU32>::default(), Arc::<Mutex<Vec<(Instant, u64)>>>::default());
        let (h, l) = (here.clone(), log.clone());
        let (sink, join) = spawn("hall".into(), FrameRate::Fps30, Box::new(move || Ok(Box::new(Hall(h, l)) as Box<dyn VideoOut>)), Box::new(|| true), Box::new(|| ())).unwrap();
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !done() {
                assert!(Instant::now() < end, "{what}");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let old = frame(1);
        sink.submit(old.clone());
        wait("never rested", &|| !sink.full_rate());
        let t = Instant::now();
        sink.submit(frame(2));
        wait("the old picture is still held", &|| Arc::strong_count(&old) == 1);
        wait("a new one is not sent at once", &|| log.lock().unwrap().last().is_some_and(|f| f.1 == 2));
        assert!(t.elapsed() < RESTING / 2, "a new one took {:?}", t.elapsed());
        sink.submit(Arc::new(Frame { motion: Motion::Video, ..(*frame(3)).clone() }));
        std::thread::sleep(RESTING / 4);
        assert_eq!(log.lock().unwrap().last().unwrap().1, 2, "a step of a video is not sent for nobody");
        here.store(1, Relaxed);
        wait("the newest one never went out at full speed", &|| sink.full_rate() && log.lock().unwrap().iter().filter(|f| f.1 == 3).count() > 5);
        here.store(0, Relaxed);
        wait("never rested again", &|| !sink.full_rate());
        let t = Instant::now();
        sink.stop();
        join.join().unwrap();
        assert!(t.elapsed() < Duration::from_millis(90), "stopping took {:?}", t.elapsed());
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
        let (slow, h1) = spawn("slow".into(), FrameRate::Fps30, Box::new(move || Ok(Box::new(Blocking(s1, n1)) as Box<dyn VideoOut>)), Box::new(|| true), Box::new(|| ())).unwrap();
        let n2 = fast_n.clone();
        let (fast, h2) = spawn("fast".into(), FrameRate::Fps30, Box::new(move || Ok(Box::new(Blocking(Duration::ZERO, n2)) as Box<dyn VideoOut>)), Box::new(|| true), Box::new(|| ())).unwrap();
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
            Box::new(|| ()),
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
        let (sink, h) = spawn("flaky".into(), FrameRate::Fps60, Box::new(move || Ok(Box::new(Flaky(b, d)) as Box<dyn VideoOut>)), Box::new(|| true), Box::new(|| ())).unwrap();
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
        let (sink, h) = spawn("bad".into(), FrameRate::Fps30, Box::new(|| Err("NDI runtime missing".into())), Box::new(|| true), Box::new(|| ())).unwrap();
        h.join().unwrap();
        assert_eq!(sink.state(), SinkState::Error("NDI runtime missing".into()));
    }
}
