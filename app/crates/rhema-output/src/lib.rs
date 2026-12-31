//! Compositor thread, frames, fan-out and paced sinks (04-outputs, ARCH §6–7).
//!
//! The app calls [`OutputService`]: `configure` / `stop` outputs, `submit(Arc<ProgramState>)`
//! for every `Effect::Render`, `set_page` for long-verse paging, and `status` for the UI and
//! diagnostics.

pub mod compositor;
pub mod frame;
pub mod ndi_out;
pub mod omt_out;
pub mod paced;
pub mod pacing;
pub mod pixels_sink;
pub mod probe;
pub mod service;
pub mod sink;
pub mod slot;
pub mod video;

pub use compositor::{Fault, Health, Limits, LookKey, OnChange, PartLook, Parts, Problem, WordEnds, initial_state};
pub use rhema_core::OutputId;
pub use rhema_ndi::LoadOptions;
pub use frame::{Frame, FrameRev, LookId, Motion, metadata_attr};
pub use paced::VideoOut;
pub use rhema_ndi::{AlphaMode, FrameRate};
pub use rhema_program::KeyedBlack;
pub use service::{CompositorSnapshot, OutputConfig, OutputError, OutputGen, OutputKind, OutputService, OutputStatus, PacedFactory, ServiceOptions, ThemeAssets, Uses};
pub use sink::{Sink, SinkSnapshot, SinkState};
pub use slot::Offer;
pub use video::{VideoProblem, Videos};
