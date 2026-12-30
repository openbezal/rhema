//! Logging, rotation, latency marks and diagnostics export (ARCH §9, REL-50–62).
//!
//! - [`init`]: global `tracing` logger writing `rhema.log` off-thread in the
//!   `[YYYY-MM-DD][HH:MM:SS.mmm][target][LEVEL] msg` format (UTC, ms), rotated 5 MB × 10, with a
//!   panic hook.
//! - [`lat`] / [`lat_with`]: `[LAT]` marks under one [`TraceId`].
//! - [`export`]: diagnostics bundle text with the privacy notice first and secrets redacted.
#![forbid(unsafe_code)]

pub mod export;
pub mod format;
pub mod init;
pub mod lat;
pub mod rotate;
pub mod stamp;

pub use export::{DiagnosticsInput, PRIVACY_NOTICE, Redactor, build_bundle, collect_logs};
pub use init::{LogConfig, LogGuard, init};
pub use lat::{TraceId, lat, lat_with};
