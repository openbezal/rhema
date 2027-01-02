//! The video behind the theme being edited, playing on the builder's canvas. It is the outputs' own
//! decoder, so a theme that is also on air is not decoded twice and is at the same moment.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rhema_output::Videos;
use rhema_output::video::{VideoProblem, Viewer};
use rune::Pixels;

use super::films::Film;

/// Smooth enough to judge a background by, at half the work of an output.
const GAP: Duration = Duration::from_millis(66);

/// The file on the canvas and what it shows now.
#[derive(Clone)]
struct Shown {
    asset: String,
    path: PathBuf,
    pixels: Pixels,
}

pub struct Player {
    videos: Videos,
    viewer: Viewer,
    shown: Arc<Mutex<Option<Shown>>>,
}

impl Player {
    pub fn new(videos: Videos) -> Player {
        let shown: Arc<Mutex<Option<Shown>>> = Arc::default();
        // Straight from the decoding thread into the picture; the window notices by itself.
        let (screen, from) = (shown.clone(), videos.clone());
        let viewer = videos.viewer(move || {
            let now = screen.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if let Some(s) = now
                && let Some(new) = from.picture(&s.asset)
            {
                s.pixels.set_shared(new.picture.width, new.picture.height, new.picture.rgba);
            }
        });
        Player { videos, viewer, shown }
    }

    pub fn videos(&self) -> Videos {
        self.videos.clone()
    }

    pub fn retry(&self, asset: &str) {
        self.videos.retry(asset);
    }

    /// Play `asset`, or nothing. Called often; only a change does anything.
    pub fn play(&mut self, asset: Option<&str>, find: impl Fn(&str) -> Option<Film>) {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if asset.is_none() && shown.is_none() {
            return;
        }
        let film = asset.and_then(&find);
        // The file may turn up later than the theme.
        let path = film.as_ref().map(|f| f.path.clone()).unwrap_or_default();
        if shown.as_ref().is_some_and(|s| Some(s.asset.as_str()) == asset && s.path == path) {
            return;
        }
        let first = film.as_ref().and_then(|f| f.first.as_ref()?.to_rgba());
        // Its own copy: the gallery's still must not start moving.
        let pixels = first.map_or_else(Pixels::default, |(w, h, px)| Pixels::from_rgba(w, h, px));
        *shown = asset.map(|a| Shown { asset: a.to_owned(), path: path.clone(), pixels });
        drop(shown);
        self.viewer.set(GAP, asset.map(|a| (a, path.as_path(), true)));
    }

    /// The moving picture of `asset`, when it is the one playing.
    pub fn picture(&self, asset: &str) -> Option<Pixels> {
        let shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        shown.as_ref().filter(|s| s.asset == asset).map(|s| s.pixels.clone())
    }

    /// Why `asset` is not playing, in words for the operator.
    pub fn problem(&self, asset: &str) -> Option<String> {
        self.videos.problem(asset).map(VideoProblem::message).map(str::to_owned)
    }
}
