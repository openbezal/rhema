//! Libraries, playlists, quick texts and timers as stored data.

use serde::{Deserialize, Serialize};

use super::{ArrangementId, EntryId, LibraryId, PlaylistId, SongId, TemplateId, TimerId};

/// A named collection of songs. A hymn book is a library with a short code ("GHS").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub id: LibraryId,
    pub name: String,
    pub code: Option<String>,
    pub songs: usize,
}

/// Words that are not a song (SONG-90). `{clock}` and `{countdown}` are filled in when shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickText {
    pub words: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryItem {
    Song {
        song: SongId,
        arrangement: ArrangementId,
        /// "Arrangement changed" until the operator opens the entry (SONG-113).
        arrangement_changed: bool,
    },
    Text(QuickText),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistEntry {
    pub id: EntryId,
    pub item: EntryItem,
    /// Theme for this service (SONG-47).
    pub theme: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistInfo {
    pub id: PlaylistId,
    pub library: Option<LibraryId>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    pub info: PlaylistInfo,
    pub entries: Vec<PlaylistEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// `None` for a built-in, which can be copied but not changed or deleted (SONG-92).
    pub id: Option<TemplateId>,
    pub name: String,
    pub text: QuickText,
}

/// The built-in quick texts of SONG-90.
pub fn built_in_templates() -> Vec<Template> {
    [
        ("Welcome", "Welcome", None),
        ("Praise & worship", "Praise & worship", None),
        ("Let us pray", "Let us pray", None),
        ("Offering", "Offering", None),
        ("Sermon", "Sermon", None),
        ("Announcements", "Announcements", None),
        ("Countdown", "{countdown}", Some("We start soon")),
        ("Benediction", "Benediction", None),
    ]
    .into_iter()
    .map(|(name, words, caption)| Template {
        id: None,
        name: name.into(),
        text: QuickText {
            words: words.into(),
            caption: caption.map(str::to_owned),
        },
    })
    .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TimerKind {
    Countdown {
        length_ms: u64,
    },
    /// Minutes after midnight, local time.
    CountdownTo {
        minute_of_day: u16,
    },
    CountUp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtZero {
    #[default]
    Stop,
    Overtime,
    Message(String),
}

/// Survives a restart: a running timer is its start instant (SONG-97).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TimerState {
    #[default]
    Ready,
    Running {
        /// Unix time in milliseconds at which the elapsed time was zero.
        started_at_ms: i64,
    },
    Paused {
        elapsed_ms: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub id: TimerId,
    pub name: String,
    pub kind: TimerKind,
    #[serde(default)]
    pub at_zero: AtZero,
    #[serde(default)]
    pub state: TimerState,
}
