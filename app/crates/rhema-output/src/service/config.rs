//! Output configuration, status and error types.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use rhema_core::{OutputId, PresentRev};
use rhema_ndi::{AlphaMode, FrameRate};
use rhema_program::KeyedBlack;

use crate::compositor::LookKey;
use crate::paced::VideoOut;
use crate::sink::{SinkSnapshot, SinkState};

/// Transport revision of an output, bumped on every start/stop/edit (ARCH §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputGen(pub u64);

/// A transport factory for custom paced outputs (tests, future OMT).
pub type PacedFactory = Arc<dyn Fn() -> Result<Box<dyn VideoOut>, String> + Send + Sync>;

/// Where an output's frames go.
#[derive(Clone)]
pub enum OutputKind {
    /// An NDI sender with its own paced thread.
    Ndi { source_name: String, rate: FrameRate },
    /// A projector window showing a shared `Pixels`. It counts as an audience only while
    /// `on_display` is true: the app sets it when the window is on its display (OUT-60).
    Projector { pixels: rune::Pixels, on_display: Arc<AtomicBool> },
    /// An operator monitor showing a shared `Pixels`. Never an audience.
    Monitor(rune::Pixels),
    /// A tap that keeps the latest frame (monitors read it with [`OutputService::latest_frame`]).
    Tap,
    /// A custom paced transport.
    Paced { name: String, rate: FrameRate, factory: PacedFactory },
}

impl std::fmt::Debug for OutputKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OutputKind::Ndi { source_name, rate } => write!(f, "Ndi({source_name:?}, {}fps)", rate.fps()),
            OutputKind::Projector { on_display, .. } => write!(f, "Projector(on display: {})", on_display.load(Relaxed)),
            OutputKind::Monitor(_) => f.write_str("Monitor"),
            OutputKind::Tap => f.write_str("Tap"),
            OutputKind::Paced { name, rate, .. } => write!(f, "Paced({name:?}, {}fps)", rate.fps()),
        }
    }
}

/// An output's configuration (persisted by the app; runtime status never is, OUT-65).
#[derive(Clone, Debug)]
pub struct OutputConfig {
    pub kind: OutputKind,
    pub width: u32,
    pub height: u32,
    pub alpha: AlphaMode,
    pub theme: String,
    pub keyed_black: KeyedBlack,
    /// Draw the probe stamp (latency testing only).
    pub stamp: bool,
    /// The main output: page breaks are computed against it (OUT-07).
    pub main: bool,
}

impl OutputConfig {
    pub fn ndi(name: &str, rate: FrameRate, width: u32, height: u32) -> Self {
        OutputConfig {
            kind: OutputKind::Ndi { source_name: name.into(), rate },
            width,
            height,
            alpha: AlphaMode::Straight,
            theme: crate::compositor::DEFAULT_THEME.into(),
            keyed_black: KeyedBlack::Transparent,
            stamp: false,
            main: false,
        }
    }
    pub fn projector(pixels: rune::Pixels, on_display: Arc<AtomicBool>, width: u32, height: u32) -> Self {
        OutputConfig { kind: OutputKind::Projector { pixels, on_display }, alpha: AlphaMode::None, ..Self::ndi("", FrameRate::Fps30, width, height) }
    }
    pub fn monitor(px: rune::Pixels, width: u32, height: u32) -> Self {
        OutputConfig { kind: OutputKind::Monitor(px), alpha: AlphaMode::None, ..Self::ndi("", FrameRate::Fps30, width, height) }
    }
    pub fn tap(width: u32, height: u32, alpha: AlphaMode) -> Self {
        OutputConfig { kind: OutputKind::Tap, alpha, ..Self::ndi("", FrameRate::Fps30, width, height) }
    }
    pub(super) fn look(&self) -> LookKey {
        LookKey {
            width: self.width,
            height: self.height,
            alpha: self.alpha,
            theme: self.theme.clone(),
            keyed_black: self.keyed_black,
            stamp: self.stamp,
        }
    }
    pub(super) fn ndi_name(&self) -> Option<&str> {
        match &self.kind {
            OutputKind::Ndi { source_name, .. } => Some(source_name),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OutputError {
    #[error("resolution {0}x{1} is not supported")]
    BadResolution(u32, u32),
    #[error("NDI source name {0:?} is already used by another output")]
    DuplicateName(String),
    #[error("NDI source name must not be empty")]
    EmptyName,
    #[error("could not start the output thread: {0}")]
    Spawn(String),
    #[error("there is no such output")]
    Unknown,
}

/// Observed output state (OUT-47), carrying the generation it describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputStatus {
    pub id: OutputId,
    pub generation: OutputGen,
    pub state: SinkState,
    pub stats: SinkSnapshot,
    pub main: bool,
}

/// Compositor numbers for diagnostics and the Live monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositorSnapshot {
    pub renders: u64,
    pub skipped: u64,
    pub errors: u64,
    pub last_render_us: u64,
    pub frame_rev: u64,
    /// Page `page` (0-based) of `pages` for Live content at `pages_rev`.
    pub pages_rev: PresentRev,
    pub pages: u64,
    pub page: u64,
}
