//! NDI runtime loader and paced sender (FFI isolated here).
//!
//! - [`loader`] resolves the NDI runtime library at **run time** (OUT-37), loads it once per
//!   process and keeps it until exit (OUT-36), with an optional checksum hook (OUT-38).
//! - [`Sender`] wraps one `NDIlib_send_instance_t`; it is created, used and destroyed on one
//!   thread by its owner, never under a shared lock (OUT-34/35).
//! - [`Finder`] / [`Receiver`] exist for the latency probe (`tools/rhema-probe`).
//! - [`alpha`] converts Rune's straight-alpha readback to an output's alpha mode (OUT-04).
//! - [`thread_qos`] raises a pacing thread's scheduling class (macOS QoS).
//!
//! `unsafe` is denied crate-wide and allowed only at the individual FFI sites.

pub mod alpha;
mod ffi;
pub mod loader;
pub mod memory;
mod recv;
mod send;
pub mod thread_qos;

pub use alpha::AlphaMode;
pub use loader::{LoadError, LoadOptions, NdiRuntime, Verifier};
pub use recv::{Finder, ReceivedFrame, Receiver, SourceInfo};
pub use send::{FrameRate, PixelFormat, Sender, VideoFrame};

/// Errors from sender / receiver operations (the loader has its own [`LoadError`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NdiError {
    #[error("NDI sender name must be 1–253 characters without NUL: {0:?}")]
    BadName(String),
    #[error("NDIlib_send_create failed for {0:?} (duplicate name, network or firewall?)")]
    CreateFailed(String),
    #[error("NDIlib_recv_create_v3 failed for source {0:?}")]
    RecvCreateFailed(String),
    #[error("NDIlib_find_create_v2 failed")]
    FindCreateFailed,
    #[error("frame buffer too small: {have} bytes, need {need}")]
    BufferTooSmall { have: usize, need: usize },
    #[error("bad frame geometry {width}x{height}")]
    BadGeometry { width: u32, height: u32 },
}
