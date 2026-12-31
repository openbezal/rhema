//! `/api/v1/status` body (CTL §3), derived from `Core` by the effect runner (ARCH-29).
//!
//! The app builds a [`StatusSnapshot`] with [`StatusSnapshot::from_core`] after every `apply` that
//! changed a status field and publishes it as an `Arc`; the server only reads it through the
//! closure handed to it. Cleared values are `null` (CTL-23).

use rhema_core::{ClearMode, Core, LiveContent};
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StatusSnapshot {
    // ✱ = key kept from the Tauri API.
    /// ✱
    pub on_air: bool,
    pub black: bool,
    pub cleared: bool,
    pub clear_mode: &'static str,
    /// ✱ (#185)
    pub auto_broadcast: bool,
    pub follow: bool,
    /// ✱ e.g. `"John 3:16 (KJV)"`, `null` when nothing is live.
    pub live_verse: Option<String>,
    pub live: LiveStatus,
    pub preview: Option<PreviewStatus>,
    /// ✱
    pub queue_length: usize,
    /// 1-based index of the active Queue row.
    pub queue_active: Option<usize>,
    /// ✱
    pub active_theme: Option<String>,
    /// ✱
    pub confidence_threshold: f32,
    pub transcription: TranscriptionStatus,
    pub outputs: Vec<OutputStatus>,
    pub session_revision: u64,
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LiveStatus {
    pub revision: u64,
    pub reference: Option<String>,
    pub translation: Option<String>,
    pub secondary: Option<String>,
    pub verses: Vec<u16>,
    /// The song slide on screen. Left out when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song: Option<SongStatus>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SongStatus {
    pub title: String,
    /// "Verse 1", "Chorus", "Blank"…
    pub part: String,
    /// 1-based place in the song.
    pub slide: u16,
    pub slides: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PreviewStatus {
    pub reference: String,
    pub translation: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TranscriptionStatus {
    pub running: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OutputStatus {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub fps: Option<u32>,
}

/// Status facts that live outside `Core` (output services, the build). Supplied by the effect runner
/// alongside `Core`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusExtras {
    pub outputs: Vec<OutputStatus>,
    pub version: String,
}

fn clear_mode_name(m: ClearMode) -> &'static str {
    match m {
        ClearMode::Transparent => "transparent",
        ClearMode::Black => "black",
        ClearMode::Background => "background",
    }
}

impl StatusSnapshot {
    pub fn from_core(core: &Core, extras: &StatusExtras) -> Self {
        let (live, live_verse, cleared) = match &core.live.content {
            LiveContent::Scripture {
                passage,
                primary,
                secondary,
                verses,
            } => {
                let reference = passage.to_string();
                (
                    LiveStatus {
                        revision: core.live.rev.0,
                        reference: Some(reference.clone()),
                        translation: Some(primary.to_string()),
                        secondary: secondary.as_ref().map(ToString::to_string),
                        verses: verses.iter().map(|v| v.verse.verse).collect(),
                        song: None,
                    },
                    Some(format!("{reference} ({primary})")),
                    false,
                )
            }
            LiveContent::Song(cue) => (
                LiveStatus {
                    revision: core.live.rev.0,
                    song: Some(SongStatus {
                        title: cue.title.to_string(),
                        part: cue.group.to_string(),
                        slide: cue.number,
                        slides: cue.total,
                    }),
                    ..LiveStatus::default()
                },
                None,
                false,
            ),
            LiveContent::Cleared(_) => (
                LiveStatus {
                    revision: core.live.rev.0,
                    ..LiveStatus::default()
                },
                None,
                true,
            ),
        };
        let queue_active = core
            .queue_active
            .and_then(|id| core.queue.iter().position(|q| q.id == id))
            .map(|i| i + 1);
        StatusSnapshot {
            on_air: core.on_air,
            black: core.black,
            cleared,
            clear_mode: clear_mode_name(core.clear_mode),
            auto_broadcast: core.auto,
            follow: core.follow,
            live_verse,
            live,
            preview: core.preview.map(|p| PreviewStatus {
                reference: p.to_string(),
                translation: core.primary.to_string(),
            }),
            queue_length: core.queue.len(),
            queue_active,
            active_theme: core.main_theme.as_ref().map(ToString::to_string),
            confidence_threshold: f32::from(core.detect_threshold) / 1000.0,
            transcription: TranscriptionStatus {
                running: core.listening,
                connected: core.run.is_some(),
            },
            outputs: extras.outputs.clone(),
            session_revision: core.session.0,
            version: extras.version.clone(),
        }
    }
}
