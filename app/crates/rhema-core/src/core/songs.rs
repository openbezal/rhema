//! Song slides on the shared Live (SONG-08 – SONG-14, SONG-74, SONG-100, SONG-101).
//!
//! The app hands over the running order as cues; keys are opaque here, so this crate knows nothing
//! of libraries or arrangements. A cue on screen is a copy: a new running order never changes it.

use super::*;

/// Names one slide in the running order. It stays the same while songs are edited.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CueKey(pub Arc<str>);

/// One slide of the running order, with everything a screen needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SongCue {
    pub key: CueKey,
    /// Which song or quick text of the running order it belongs to.
    pub item: u32,
    /// Which "Jump to" chip of that item, 1-based (SONG-57).
    pub chip: u16,
    pub title: Arc<str>,
    /// "Verse 1", "Blank" or "Text".
    pub group: Arc<str>,
    /// Lines joined with `\n`. Empty on Blank.
    pub words: Arc<str>,
    pub caption: Option<Arc<str>>,
    /// 1-based place in the item, and how many slides the item has.
    pub number: u16,
    pub total: u16,
    /// False for a title, an instrumental and the like, which nobody sings (SONG-20).
    pub sung: bool,
}

/// The product the operator is looking at: it decides which Preview "Show on screen" means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Desk {
    #[default]
    Bible,
    Songs,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SongDesk {
    pub run: Arc<[SongCue]>,
    pub preview: Option<CueKey>,
    /// The last slide shown. Clear keeps it, so Next carries on from there (SONG-74).
    pub last: Option<CueKey>,
    /// All slides of the song on screen. They stay while another song is open on the desk.
    pub live: Arc<[SongCue]>,
    /// Follow the singing. Off at every launch (SONG-142).
    pub follow: bool,
    /// When Clear took a song off the screen.
    pub(super) cleared_at: Millis,
}

/// How long after Clear the words heard are still taken for the song's.
const STILL_SINGING_MS: u64 = 30_000;

impl SongDesk {
    fn find(&self, key: &CueKey) -> Option<usize> {
        self.run.iter().position(|c| c.key == *key)
    }

    /// Every slide of the song that the slide at `at` belongs to.
    fn item_of(&self, at: usize) -> Arc<[SongCue]> {
        let item = self.run.get(at).map(|c| c.item);
        self.run.iter().filter(|c| Some(c.item) == item).cloned().collect()
    }

    pub fn preview_cue(&self) -> Option<&SongCue> {
        self.preview.as_ref().and_then(|k| self.find(k)).and_then(|i| self.run.get(i))
    }
}

/// What Clear took off the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BeforeClear {
    Passage(Passage),
    Song(Arc<SongCue>),
}

impl Core {
    /// The song slide on screen, if any.
    pub fn live_song(&self) -> Option<&Arc<SongCue>> {
        match &self.live.content {
            LiveContent::Song(cue) => Some(cue),
            _ => None,
        }
    }

    /// Where Next counts from: the slide on screen, or the last one if the screen was cleared.
    fn song_place(&self) -> Option<usize> {
        let key = match &self.live.content {
            LiveContent::Song(cue) => Some(&cue.key),
            LiveContent::Cleared(_) => self.songs.last.as_ref(),
            LiveContent::Scripture { .. } => None,
        };
        key.and_then(|k| self.songs.find(k))
    }

    /// A new running order. It never touches Live (SONG-14). Preview stays where it can.
    pub(super) fn set_song_run(&mut self, run: Arc<[SongCue]>, preview: Option<CueKey>) {
        self.songs.run = run;
        // An edited song is followed by its new words; the slide on screen stays as it was.
        if let Some(at) = self.live_song().map(|c| c.key.clone()).and_then(|k| self.songs.find(&k)) {
            self.songs.live = self.songs.item_of(at);
        }
        let wanted = preview.or_else(|| self.songs.preview.take());
        self.songs.preview = wanted.filter(|k| self.songs.find(k).is_some()).or_else(|| self.songs.run.first().map(|c| c.key.clone()));
    }

    pub(super) fn preview_song(&mut self, key: CueKey) -> Outcome {
        if self.songs.find(&key).is_none() {
            return Outcome::NoOp("no such slide");
        }
        self.songs.preview = Some(key);
        Outcome::Applied
    }

    pub(super) fn present_song(&mut self, key: &CueKey) -> Outcome {
        match self.songs.find(key) {
            Some(i) => self.present_song_at(i),
            None => Outcome::NoOp("no such slide"),
        }
    }

    fn present_song_at(&mut self, at: usize) -> Outcome {
        let Some(cue) = self.songs.run.get(at).cloned() else { return Outcome::NoOp("no such slide") };
        self.show_song(Arc::new(cue));
        Outcome::Applied
    }

    pub(super) fn show_song(&mut self, cue: Arc<SongCue>) {
        self.songs.last = Some(cue.key.clone());
        if let Some(at) = self.songs.find(&cue.key) {
            self.songs.preview = Some(cue.key.clone());
            self.songs.live = self.songs.item_of(at);
        }
        self.commit(LiveContent::Song(cue), true);
        self.explicit_clear = false;
        self.before_clear = None;
        self.black = false;
    }

    /// The singing has moved on. It never brings in another song, never undoes the operator, and
    /// does nothing under Black or after Clear. With LIVE off it does move, so that a song can be
    /// practised: no output shows it then (SONG-143).
    pub(super) fn song_heard(&mut self, slide: &CueKey, seen: PresentRev) -> Outcome {
        if !self.songs.follow {
            return Outcome::NoOp("following the singing is off");
        }
        let Some(now) = self.live_song().map(|c| c.key.clone()) else { return Outcome::NoOp("no song is on screen") };
        if self.black {
            return Outcome::NoOp("nothing is being shown");
        }
        if self.live.rev != seen {
            return Outcome::NoOp("the screen changed since");
        }
        if *slide == now {
            return Outcome::NoOp("already on screen");
        }
        let song = &self.songs.live;
        if !song.iter().any(|c| c.key == now) {
            return Outcome::NoOp("no such slide");
        }
        let Some(cue) = song.iter().find(|c| c.key == *slide).cloned() else { return Outcome::NoOp("no such slide") };
        // Preview goes along, unless the operator has something else ready in it.
        if self.songs.preview.as_ref() == Some(&now) && self.songs.find(slide).is_some() {
            self.songs.preview = Some(slide.clone());
        }
        self.songs.last = Some(slide.clone());
        self.commit(LiveContent::Song(Arc::new(cue)), false);
        Outcome::Applied
    }

    /// While the singing is followed, sung words are not taken for Bible verses: not over the song,
    /// and not just after it was cleared (SONG-144).
    pub(super) fn is_singing(&self) -> bool {
        let just_cleared = matches!(self.before_clear, Some(BeforeClear::Song(_))) && self.now.0 < self.songs.cleared_at.0 + STILL_SINGING_MS;
        self.songs.follow && (self.live_song().is_some() || just_cleared)
    }

    pub(super) fn present_song_preview(&mut self) -> Outcome {
        match self.songs.preview.clone() {
            Some(k) => self.present_song(&k),
            None => Outcome::NoOp("nothing in Preview"),
        }
    }

    pub(super) fn step_song(&mut self, forward: bool) -> Outcome {
        let Some(at) = self.song_place() else { return self.present_song_preview() };
        match if forward { at.checked_add(1).filter(|i| *i < self.songs.run.len()) } else { at.checked_sub(1) } {
            Some(i) => self.present_song_at(i),
            None => Outcome::NoOp(if forward { "End of playlist" } else { "Start of playlist" }),
        }
    }

    /// The first slide of the n-th "Jump to" chip of the song in Preview.
    pub(super) fn jump_song(&mut self, chip: u16) -> Outcome {
        let Some(item) = self.songs.preview_cue().map(|c| c.item) else { return Outcome::NoOp("no song is open") };
        match self.songs.run.iter().position(|c| c.item == item && c.chip == chip) {
            Some(i) => self.present_song_at(i),
            None => Outcome::NoOp("no such part"),
        }
    }

    /// The first slide of the next or previous song.
    pub(super) fn step_song_item(&mut self, forward: bool) -> Outcome {
        let place = self.song_place().or_else(|| self.songs.preview.as_ref().and_then(|k| self.songs.find(k)));
        let Some(item) = place.and_then(|i| self.songs.run.get(i)).map(|c| c.item) else { return Outcome::NoOp("no song is open") };
        let run = &self.songs.run;
        let to = if forward { run.iter().position(|c| c.item > item) } else { run.iter().rev().find(|c| c.item < item).and_then(|p| run.iter().position(|c| c.item == p.item)) };
        match to {
            Some(i) => self.present_song_at(i),
            None => Outcome::NoOp(if forward { "End of playlist" } else { "Start of playlist" }),
        }
    }
}
