//! The `Sink` trait (ARCH §6) and per-sink status.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use crate::frame::Frame;
use crate::slot::{LatestSlot, Offer};

/// Backend-owned output state (OUT-47); never inferred by the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SinkState {
    Opening,
    Live,
    /// A projector whose display is not there: nobody can see it.
    Waiting,
    Error(String),
    Stopped,
}

/// Counters and state of one sink (OUT-40). "Sent" is not "received".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SinkSnapshot {
    pub submitted: u64,
    pub coalesced: u64,
    pub duplicates: u64,
    pub rejected: u64,
    pub sent: u64,
    pub repeated: u64,
    pub last_send_us: u64,
    pub last_rev: Option<u64>,
    /// Connected receivers (NDI), if known.
    pub connections: Option<u32>,
    pub last_error: Option<String>,
}

/// Something that shows frames. `submit` never blocks beyond a slot swap.
pub trait Sink: Send + Sync {
    fn submit(&self, frame: Arc<Frame>) -> Offer;
    fn state(&self) -> SinkState;
    fn snapshot(&self) -> SinkSnapshot;
    /// Signal any worker to stop (the owner joins it). Called outside every shared lock (OUT-35).
    fn stop(&self);
    /// For readers that pull frames from a tap.
    fn as_any(&self) -> &dyn std::any::Any;
    /// Whether a video on it should move at full speed. Operator monitors do with less.
    fn full_rate(&self) -> bool {
        true
    }
    /// The least time between two pictures of a fade that this can show.
    fn gap(&self) -> Duration {
        Duration::from_nanos(16_666_667)
    }
}

pub(crate) const ST_OPENING: u8 = 0;
pub(crate) const ST_LIVE: u8 = 1;
pub(crate) const ST_ERROR: u8 = 2;
pub(crate) const ST_STOPPED: u8 = 3;

/// Shared bookkeeping for sinks: the slot (only lock) plus atomics.
#[derive(Default)]
pub struct SinkCore {
    pub slot: LatestSlot,
    pub state: AtomicU8,
    pub sent: AtomicU64,
    pub repeated: AtomicU64,
    pub last_send_us: AtomicU64,
    /// `u64::MAX` = unknown.
    pub connections: AtomicU64,
}

impl SinkCore {
    pub fn new() -> Self {
        let c = SinkCore::default();
        c.connections.store(u64::MAX, Relaxed);
        c
    }

    pub fn state(&self) -> SinkState {
        match self.state.load(Relaxed) {
            ST_OPENING => SinkState::Opening,
            ST_LIVE => SinkState::Live,
            ST_ERROR => SinkState::Error(self.slot.error().unwrap_or_else(|| "unknown error".into())),
            _ => SinkState::Stopped,
        }
    }

    /// Sending works (again): forget the last error.
    pub fn recover(&self) {
        if self.state.load(Relaxed) != ST_LIVE {
            self.state.store(ST_LIVE, Relaxed);
        }
        if self.slot.error().is_some() {
            self.slot.set_error(None);
        }
    }

    pub fn fail(&self, e: impl Into<String>) {
        self.slot.set_error(Some(e.into()));
        self.state.store(ST_ERROR, Relaxed);
    }

    pub fn snapshot(&self) -> SinkSnapshot {
        let c = &self.slot.counters;
        let conn = self.connections.load(Relaxed);
        SinkSnapshot {
            submitted: c.submitted.load(Relaxed),
            coalesced: c.coalesced.load(Relaxed),
            duplicates: c.duplicates.load(Relaxed),
            rejected: c.rejected.load(Relaxed),
            sent: self.sent.load(Relaxed),
            repeated: self.repeated.load(Relaxed),
            last_send_us: self.last_send_us.load(Relaxed),
            last_rev: self.slot.last_rev().map(|r| r.0),
            connections: (conn != u64::MAX).then_some(conn as u32),
            last_error: self.slot.error(),
        }
    }
}
