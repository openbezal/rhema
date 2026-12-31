//! The latest-frame slot (ARCH §7 allowed primitive (a)): a `parking_lot::Mutex` + `Condvar`
//! held only to swap an `Arc`. Newer overwrites; revisions are monotonic (OUT-33).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use parking_lot::{Condvar, Mutex};

use crate::frame::{Frame, FrameRev};

/// Result of offering a frame to a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Stored; the slot was empty.
    Accepted,
    /// Stored, replacing a newer-than-sent frame that was never sent (`coalesced++`).
    Coalesced,
    /// Same revision as the last accepted frame: idempotent no-op.
    Duplicate,
    /// Older than the last accepted frame: rejected (`rejected++`), so a stale frame never
    /// replaces a newer Clear.
    Stale,
}

/// Counters every sink exposes (OUT-40).
#[derive(Debug, Default)]
pub struct SlotCounters {
    pub submitted: AtomicU64,
    pub coalesced: AtomicU64,
    pub duplicates: AtomicU64,
    pub rejected: AtomicU64,
}

struct Inner {
    pending: Option<Arc<Frame>>,
    last_rev: Option<FrameRev>,
    closed: bool,
    /// Last error reported by the sink's worker, kept here so the slot stays the only lock.
    error: Option<String>,
}

pub struct LatestSlot {
    inner: Mutex<Inner>,
    cv: Condvar,
    pub counters: SlotCounters,
}

impl Default for LatestSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl LatestSlot {
    pub fn new() -> Self {
        LatestSlot {
            inner: Mutex::new(Inner { pending: None, last_rev: None, closed: false, error: None }),
            cv: Condvar::new(),
            counters: SlotCounters::default(),
        }
    }

    /// Offer a frame; never blocks beyond the swap.
    pub fn offer(&self, frame: Arc<Frame>) -> Offer {
        self.counters.submitted.fetch_add(1, Relaxed);
        let mut g = self.inner.lock();
        let outcome = match g.last_rev {
            Some(last) if frame.rev < last => Offer::Stale,
            Some(last) if frame.rev == last => Offer::Duplicate,
            _ => {
                g.last_rev = Some(frame.rev);
                if g.pending.replace(frame).is_some() { Offer::Coalesced } else { Offer::Accepted }
            }
        };
        drop(g);
        match outcome {
            Offer::Stale => self.counters.rejected.fetch_add(1, Relaxed),
            Offer::Duplicate => self.counters.duplicates.fetch_add(1, Relaxed),
            Offer::Coalesced => self.counters.coalesced.fetch_add(1, Relaxed),
            Offer::Accepted => 0,
        };
        if matches!(outcome, Offer::Accepted | Offer::Coalesced) {
            self.cv.notify_one();
        }
        outcome
    }

    /// Take the pending frame, if any.
    pub fn take(&self) -> Option<Arc<Frame>> {
        self.inner.lock().pending.take()
    }

    /// Block until a frame is pending, the slot closes, or `deadline` passes.
    pub fn wait_take(&self, deadline: Instant) -> Option<Arc<Frame>> {
        let mut g = self.inner.lock();
        loop {
            if let Some(f) = g.pending.take() {
                return Some(f);
            }
            if g.closed {
                return None;
            }
            if self.cv.wait_until(&mut g, deadline).timed_out() {
                return g.pending.take();
            }
        }
    }

    /// Wake any waiter and refuse further waits (used on stop).
    pub fn close(&self) {
        self.inner.lock().closed = true;
        self.cv.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().closed
    }

    pub fn last_rev(&self) -> Option<FrameRev> {
        self.inner.lock().last_rev
    }

    pub fn set_error(&self, e: Option<String>) {
        self.inner.lock().error = e;
    }

    pub fn error(&self) -> Option<String> {
        self.inner.lock().error.clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::ffi::CString;

    use rhema_core::PresentRev;
    use rhema_ndi::AlphaMode;

    use super::*;
    use crate::frame::LookId;

    pub fn frame(rev: u64) -> Arc<Frame> {
        let now = Instant::now();
        Arc::new(Frame {
            look: LookId(0),
            rev: FrameRev(rev),
            present_rev: PresentRev(rev),
            page: 0,
            pages: 1,
            motion: Default::default(),
            trace: rev,
            width: 2,
            height: 2,
            alpha: AlphaMode::Straight,
            pixels: Arc::from(vec![0u8; 16]),
            accepted_at: now,
            ready_at: now,
            accepted_epoch_ms: 0,
            render_us: 0,
            metadata: CString::default(),
        })
    }

    #[test]
    fn revisions_are_monotonic() {
        let s = LatestSlot::new();
        assert_eq!(s.offer(frame(5)), Offer::Accepted);
        assert_eq!(s.offer(frame(5)), Offer::Duplicate);
        assert_eq!(s.offer(frame(4)), Offer::Stale, "a stale frame never replaces a newer one");
        assert_eq!(s.offer(frame(7)), Offer::Coalesced, "6..7 replaced the unsent 5");
        assert_eq!(s.take().unwrap().rev, FrameRev(7));
        assert_eq!(s.offer(frame(6)), Offer::Stale, "even after the slot drained");
        assert_eq!(s.offer(frame(8)), Offer::Accepted);
        let c = &s.counters;
        assert_eq!((c.submitted.load(Relaxed), c.duplicates.load(Relaxed), c.rejected.load(Relaxed), c.coalesced.load(Relaxed)), (6, 1, 2, 1));
    }

    #[test]
    fn hundred_rapid_offers_leave_the_last() {
        let s = LatestSlot::new();
        for r in 1..=100 {
            s.offer(frame(r));
        }
        assert_eq!(s.take().unwrap().rev, FrameRev(100));
        assert_eq!(s.counters.coalesced.load(Relaxed), 99);
    }

    #[test]
    fn close_wakes_a_waiter() {
        let s = Arc::new(LatestSlot::new());
        let s2 = s.clone();
        let h = std::thread::spawn(move || s2.wait_take(Instant::now() + std::time::Duration::from_secs(10)));
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.close();
        assert!(h.join().unwrap().is_none());
    }
}
