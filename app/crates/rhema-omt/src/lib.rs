//! Open Media Transport (OMT) runtime loader, sender and receiver (FFI isolated here).
//!
//! - [`loader`] loads `libomt` and its codec `libvmx` at **run time**, once per process, so the
//!   app starts without them. Nothing is linked and no library is in this repository.
//! - [`Sender`] wraps one `omt_send_t`; it is created, used and destroyed by one owner.
//! - [`sources`] / [`Receiver`] exist for end-to-end tests.
//!
//! Pictures travel through a lossy codec (VMX): 8-bit 4:2:2 colour and full-size alpha. The
//! library does not touch the alpha convention: straight or premultiplied is only a flag
//! ([`Alpha`]) that the receiving program may or may not honour.
//!
//! `unsafe` is denied crate-wide and allowed only at the individual FFI sites.

mod ffi;
pub mod loader;
mod recv;
mod send;

pub use loader::{LoadError, LoadOptions, OmtRuntime};
pub use recv::{ReceivedFrame, Receiver, sources};
pub use send::{MIN_SIDE, Sender, VideoFrame};

/// What a frame's alpha byte means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alpha {
    /// The alpha byte is ignored and not sent.
    Opaque,
    Straight,
    Premultiplied,
}

/// Errors from sender / receiver operations (the loader has its own [`LoadError`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OmtError {
    #[error("OMT source name must be 1–253 bytes without NUL: {0:?}")]
    BadName(String),
    #[error("could not create the OMT source {0:?} (no free port in 6400–6600, or the network is blocked)")]
    CreateFailed(String),
    #[error("could not create an OMT receiver for {0:?}")]
    RecvCreateFailed(String),
    #[error("OMT has been shut down for this process")]
    ShutDown,
    #[error("OMT is still in use by {0} sender(s) or receiver(s)")]
    InUse(usize),
    #[error("frame buffer too small: {have} bytes, need {need}")]
    BufferTooSmall { have: usize, need: usize },
    #[error("bad frame geometry {width}x{height}")]
    BadGeometry { width: u32, height: u32 },
}
