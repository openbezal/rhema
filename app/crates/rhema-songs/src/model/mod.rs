//! What the operator sees (10-songs §2): songs, groups, slides, arrangements, libraries,
//! playlists, quick texts and timers. Plain data and rules, no I/O.

mod credits;
mod ids;
mod library;
mod song;
#[cfg(test)]
mod tests;

pub use credits::{Credits, DEFAULT_CREDITS_FORMAT, HymnNumber, Rights};
pub use ids::{ArrangementId, EntryId, LibraryId, PlaylistId, SongId, TemplateId, TimerId};
pub use library::{
    AtZero, EntryItem, Library, Playlist, PlaylistEntry, PlaylistInfo, QuickText, Template, Timer,
    TimerKind, TimerState, built_in_templates,
};
pub use song::{
    Arrangement, Group, GroupId, Occurrence, OccurrenceId, Slide, SlideId, Song, SongError, limits,
};
