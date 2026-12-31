//! Output configuration, status and error types.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use rhema_core::{Desk, Live, ProgramState, OutputId};
use rhema_ndi::{AlphaMode, FrameRate};
use rhema_program::KeyedBlack;

use crate::compositor::LookKey;
use crate::paced::VideoOut;
use crate::sink::{SinkSnapshot, SinkState};

/// Transport revision of an output, bumped on every start/stop/edit (ARCH §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputGen(pub u64);

/// A transport factory for custom paced outputs (tests, OMT).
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

/// What an output is for: verses, songs or both, and the theme songs have there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Uses {
    pub bible: bool,
    pub songs: bool,
    /// `None` = the same as for verses.
    pub song_theme: Option<String>,
}

impl Default for Uses {
    fn default() -> Self {
        Uses { bible: true, songs: true, song_theme: None }
    }
}

impl Uses {
    /// Whose words this output shows now: the newest it is for (OUT-68).
    pub(crate) fn desk(&self, state: &ProgramState) -> Desk {
        state.desk_for(self.bible, self.songs)
    }
    pub(crate) fn live<'a>(&self, state: &'a ProgramState) -> &'a Live {
        state.live_of(self.desk(state))
    }
    /// The theme to draw with while `what` is Live, and whether its words are shown at all. An
    /// output that does not show them looks as it does when it is clear.
    pub(crate) fn pick<'a>(&'a self, theme: &'a str, what: Desk) -> (&'a str, bool) {
        let songs = self.song_theme.as_deref().unwrap_or(theme);
        match (what, self.bible, self.songs) {
            (Desk::Bible, true, _) => (theme, true),
            (Desk::Songs, _, true) => (songs, true),
            (Desk::Bible, false, true) => (songs, false),
            _ => (theme, false),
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
    /// For verses.
    pub theme: String,
    pub uses: Uses,
    pub keyed_black: KeyedBlack,
    /// Draw the probe stamp (latency testing only).
    pub stamp: bool,
}

impl OutputConfig {
    pub fn ndi(name: &str, rate: FrameRate, width: u32, height: u32) -> Self {
        OutputConfig {
            kind: OutputKind::Ndi { source_name: name.into(), rate },
            width,
            height,
            alpha: AlphaMode::Straight,
            theme: crate::compositor::DEFAULT_THEME.into(),
            uses: Uses::default(),
            keyed_black: KeyedBlack::Transparent,
            stamp: false,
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
    pub(super) fn look(&self, what: Desk) -> LookKey {
        let (theme, shown) = self.uses.pick(&self.theme, what);
        LookKey {
            width: self.width,
            height: self.height,
            alpha: self.alpha,
            theme: theme.to_owned(),
            shown,
            of: (self.theme.clone(), self.uses.clone()),
            keyed_black: self.keyed_black,
            stamp: self.stamp,
        }
    }
    /// The name on the network, and whether it is NDI's: each protocol has names of its own.
    pub(super) fn feed_name(&self) -> Option<(bool, &str)> {
        match &self.kind {
            OutputKind::Ndi { source_name, .. } => Some((true, source_name)),
            OutputKind::Paced { name, .. } => Some((false, name)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OutputError {
    #[error("resolution {0}x{1} is not supported")]
    BadResolution(u32, u32),
    #[error("source name {0:?} is already used by another output")]
    DuplicateName(String),
    #[error("source name must not be empty")]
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
}

/// Compositor numbers for diagnostics and the Live monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositorSnapshot {
    pub renders: u64,
    pub skipped: u64,
    pub errors: u64,
    pub last_render_us: u64,
    pub frame_rev: u64,
}
