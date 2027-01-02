//! `[LAT]` latency marks (ARCH §9, REL-53).
//!
//! A [`TraceId`] is created when an input is accepted and carried through `apply` → render →
//! send. Each mark is one log line: `[LAT] <mark> trace=<id> t=<epoch ms>[ <extra>]`. Times are host
//! epoch milliseconds; durations inside one thread should use `Instant` and go in `extra`.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::stamp::epoch_ms;

/// Log target of every latency mark, so marks are never filtered below Info.
pub const LAT_TARGET: &str = "rhema::lat";

/// Correlates the marks of one input across threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TraceId(pub u64);

static NEXT: AtomicU64 = AtomicU64::new(1);

impl TraceId {
    /// A process-unique id.
    pub fn next() -> Self {
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for TraceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:x}", self.0)
    }
}

/// The text of a mark (kept separate so tests and the replay tool can check the exact shape).
pub fn lat_line(trace: TraceId, mark: &str, at: SystemTime, extra: Option<&str>) -> String {
    match extra {
        Some(e) if !e.is_empty() => format!("[LAT] {mark} trace={trace} t={} {e}", epoch_ms(at)),
        _ => format!("[LAT] {mark} trace={trace} t={}", epoch_ms(at)),
    }
}

/// Emits a latency mark now.
pub fn lat(trace: TraceId, mark: &str) {
    tracing::info!(target: LAT_TARGET, "{}", lat_line(trace, mark, SystemTime::now(), None));
}

/// Emits a latency mark with extra `key=value` text (e.g. `ms=3 rev=41`).
pub fn lat_with(trace: TraceId, mark: &str, extra: &str) {
    tracing::info!(target: LAT_TARGET, "{}", lat_line(trace, mark, SystemTime::now(), Some(extra)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stamp::from_epoch_ms;

    #[test]
    fn ids_are_unique_and_lines_have_the_documented_shape() {
        let a = TraceId::next();
        let b = TraceId::next();
        assert_ne!(a, b);
        let t = from_epoch_ms(1_798_621_331_042);
        assert_eq!(
            lat_line(TraceId(0x2a), "final_rx", t, None),
            "[LAT] final_rx trace=2a t=1798621331042"
        );
        assert_eq!(
            lat_line(TraceId(1), "send_done", t, Some("ms=3")),
            "[LAT] send_done trace=1 t=1798621331042 ms=3"
        );
    }
}
