//! Follow: the song on screen moves along with the singing (SONG-142 – SONG-149). The place in the
//! song is found by [`rhema_songs::following`]; `Core` has the last word on every move.

use std::sync::Arc;

use rhema_core::{Input, Outcome, PresentRev, Segment, SongCue};
use rhema_songs::following::{Follower, Slide, State};

use crate::{AppState, apply};

/// What the operator sees beside the switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    Off,
    /// No song is on screen, or the one there has no words to follow.
    NoSong,
    /// Nothing moves under Black. With LIVE off it does, so it can be practised.
    Black,
    NotListening,
    On(State),
}

/// The song being followed.
#[derive(Debug)]
pub(crate) struct Following {
    song: Arc<[SongCue]>,
    follower: Follower,
    /// The last change of the screen it knows of.
    seen: PresentRev,
    /// What it was when the desk was last drawn.
    drawn: Option<Follow>,
}

fn has_words(song: &[SongCue]) -> bool {
    song.iter().any(|c| c.sung && !c.words.is_empty())
}

/// The slide on screen, as its place in the song.
fn place(s: &AppState) -> Option<usize> {
    let key = super::live_key(s)?;
    s.core.songs.live.iter().position(|c| c.key == *key)
}

pub fn state(s: &AppState) -> Follow {
    let core = &s.core;
    if !core.songs.follow {
        return Follow::Off;
    }
    let Some(f) = &s.songs.following else { return Follow::NoSong };
    if core.black {
        Follow::Black
    } else if core.run.is_none() {
        Follow::NotListening
    } else {
        Follow::On(f.follower.state(s.now.0))
    }
}

/// Follows the slide on screen, whoever put it there. Every way a slide can change ends here before
/// the next words are looked at.
fn catch_up(s: &mut AppState) {
    let song = s.core.songs.live.clone();
    let at = place(s).filter(|_| s.core.songs.follow && has_words(&song));
    let Some(at) = at else {
        s.songs.following = None;
        return;
    };
    let (now, live) = (s.now.0, s.core.song().map_or((PresentRev(0), true), |l| (l.rev, l.by_operator)));
    match &mut s.songs.following {
        Some(f) if Arc::ptr_eq(&f.song, &song) || f.song == song => {
            f.song = song;
            // Showing the same slide once more is the operator's word too.
            if f.follower.shown() != at || (f.seen != live.0 && live.1) {
                f.follower.operator_moved(at, now);
            }
            f.seen = live.0;
        }
        _ => {
            let mut chip = None;
            let slides: Vec<Slide> = song.iter().map(|c| Slide { words: &c.words, sung: c.sung, begins_part: chip.replace(c.chip) != Some(c.chip) }).collect();
            let follower = Follower::new(&slides, at, now);
            s.songs.following = Some(Following { song, follower, seen: live.0, drawn: None });
        }
    }
}

/// Words were heard. Called once `Core` has taken them.
pub fn heard(s: &mut AppState, segment: &Segment, is_final: bool) {
    catch_up(s);
    let now = s.now.0;
    // Text sent again after a break in the connection is old: the singers are further on.
    if segment.replayed {
        return;
    }
    let Some(f) = &mut s.songs.following else { return };
    let Some(m) = f.follower.heard(segment.utterance, &segment.text, is_final, (segment.start_ms, segment.end_ms), now) else { return };
    let Some(slide) = f.song.get(m.slide).map(|c| c.key.clone()) else { return };
    let Some(seen) = s.core.song().map(|l| l.rev) else { return };
    if apply(s, Input::SongHeard { slide, seen }) == Outcome::Applied
        && let Some(f) = &mut s.songs.following
    {
        f.follower.moved(m.slide, now);
    }
}

/// Keeps up with the operator, and says whether the state shown has changed.
pub(super) fn poll(s: &mut AppState) -> bool {
    catch_up(s);
    let now = state(s);
    match &mut s.songs.following {
        Some(f) => f.drawn.replace(now) != Some(now),
        None => false,
    }
}
