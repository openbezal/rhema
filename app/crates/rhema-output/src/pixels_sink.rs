//! Projector windows and operator monitors: the compositor publishes straight into a shared
//! Rune `Pixels` from its own thread (spike S3); the window that shows it (`el().pixels(&px)`)
//! is woken by Rune and uploads once. No UI-state round trip.

use std::sync::Arc;
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use parking_lot::Mutex;

use crate::frame::{Frame, Motion};
use crate::sink::{ST_LIVE, ST_STOPPED, Sink, SinkCore, SinkSnapshot, SinkState};
use crate::slot::Offer;

/// How often an operator monitor follows a video. The words are never held back.
pub const MONITOR_GAP: Duration = Duration::from_millis(100);
/// How often it follows a fade, which is short.
const FADE_GAP: Duration = Duration::from_millis(33);

pub struct PixelsSink {
    pixels: rune::Pixels,
    /// For a projector: whether its window is on a display now. `None` = an operator monitor.
    on_display: Option<Arc<AtomicBool>>,
    /// Held while publishing, so two threads (the compositor and its watchdog) can never leave
    /// the older of two pictures in `pixels`, and nothing is published after `stop`.
    publish: Mutex<()>,
    /// For a monitor: when its picture last changed.
    shown: Mutex<Option<Instant>>,
    core: SinkCore,
}

impl PixelsSink {
    pub fn new(pixels: rune::Pixels, on_display: Option<Arc<AtomicBool>>) -> Self {
        let core = SinkCore::new();
        core.state.store(ST_LIVE, Relaxed);
        PixelsSink { pixels, on_display, publish: Mutex::new(()), shown: Mutex::new(None), core }
    }
}

impl Sink for PixelsSink {
    fn submit(&self, frame: Arc<Frame>) -> Offer {
        if self.on_display.is_none() {
            let mut shown = self.shown.lock();
            let gap = match frame.motion {
                Motion::None => Duration::ZERO,
                Motion::Video => MONITOR_GAP,
                Motion::Fade => FADE_GAP,
            };
            if shown.is_some_and(|t| t.elapsed() < gap.mul_f32(0.8)) {
                return Offer::Coalesced;
            }
            *shown = Some(Instant::now());
        }
        let outcome = self.core.slot.offer(frame);
        if matches!(outcome, Offer::Accepted | Offer::Coalesced) {
            let _turn = self.publish.lock();
            if self.core.state.load(Relaxed) == ST_STOPPED {
                return Offer::Stale;
            }
            // The slot has the newest frame offered by anyone.
            if let Some(f) = self.core.slot.take() {
                let t = Instant::now();
                self.pixels.set_shared(f.width, f.height, f.pixels.clone());
                self.core.last_send_us.store(t.elapsed().as_micros() as u64, Relaxed);
                self.core.sent.fetch_add(1, Relaxed);
            }
        }
        outcome
    }
    fn state(&self) -> SinkState {
        match self.core.state() {
            SinkState::Live if self.on_display.as_ref().is_some_and(|d| !d.load(Relaxed)) => SinkState::Waiting,
            s => s,
        }
    }
    fn snapshot(&self) -> SinkSnapshot {
        self.core.snapshot()
    }
    /// Only a projector whose window is on a display has an audience.
    fn full_rate(&self) -> bool {
        self.on_display.is_some() && self.state() == SinkState::Live
    }
    fn gap(&self) -> Duration {
        if self.on_display.is_some() { Duration::from_nanos(16_666_667) } else { FADE_GAP }
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn stop(&self) {
        let _turn = self.publish.lock();
        self.core.state.store(ST_STOPPED, Relaxed);
        if self.on_display.is_some() {
            // `Pixels` keeps its last picture: a projector window opened on it later must not
            // flash an old verse.
            self.pixels.set_shared(1, 1, Arc::from([0u8, 0, 0, 255]));
        }
    }
}

/// Keeps only the latest frame, for monitors and tests that read frames directly.
#[derive(Default)]
pub struct TapSink {
    core: SinkCore,
}

impl TapSink {
    pub fn new() -> Self {
        let core = SinkCore::new();
        core.state.store(ST_LIVE, Relaxed);
        TapSink { core }
    }
    /// The newest frame since the last call.
    pub fn take(&self) -> Option<Arc<Frame>> {
        self.core.slot.take()
    }
}

impl Sink for TapSink {
    fn submit(&self, frame: Arc<Frame>) -> Offer {
        let o = self.core.slot.offer(frame);
        if matches!(o, Offer::Accepted | Offer::Coalesced) {
            self.core.sent.fetch_add(1, Relaxed);
        }
        o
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
    fn stop(&self) {
        self.core.state.store(ST_STOPPED, Relaxed);
        self.core.slot.close();
    }
}
