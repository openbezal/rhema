//! Projector windows and operator monitors: the compositor publishes straight into a shared
//! Rune `Pixels` from its own thread (`set_shared_gpu_only`, spike S3); the window that shows
//! it (`el().pixels(&px)`) is woken by Rune and uploads once. No UI-state round trip.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use crate::frame::Frame;
use crate::sink::{ST_LIVE, ST_STOPPED, Sink, SinkCore, SinkSnapshot, SinkState};
use crate::slot::Offer;

pub struct PixelsSink {
    pixels: rune::Pixels,
    core: SinkCore,
}

impl PixelsSink {
    pub fn new(pixels: rune::Pixels) -> Self {
        let core = SinkCore::new();
        core.state.store(ST_LIVE, Relaxed);
        PixelsSink { pixels, core }
    }
}

impl Sink for PixelsSink {
    fn submit(&self, frame: Arc<Frame>) -> Offer {
        if self.core.state.load(Relaxed) == ST_STOPPED {
            return Offer::Stale;
        }
        let outcome = self.core.slot.offer(frame);
        if matches!(outcome, Offer::Accepted | Offer::Coalesced)
            && let Some(f) = self.core.slot.take()
        {
            // Publish with the slot lock released; Pixels does its own synchronisation.
            let t = std::time::Instant::now();
            self.pixels.set_shared_gpu_only(f.width, f.height, f.pixels.clone());
            self.core.last_send_us.store(t.elapsed().as_micros() as u64, Relaxed);
            self.core.sent.fetch_add(1, Relaxed);
        }
        outcome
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
