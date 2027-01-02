//! The seam between the Themes screen and wherever themes are kept (`rhema-app`'s
//! `services/themes`). Every error is a sentence for the operator.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rhema_program::Theme;
use rune::Pixels;

/// Work on files that may be large. Run it away from the desk's thread.
pub type Job<T> = Box<dyn FnOnce() -> Result<T, String> + Send>;

/// A video, ready to be used as a background.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenVideo {
    pub asset: String,
    /// The operator's own file, when there was no room for a copy.
    pub source: Option<String>,
}

pub trait ThemeLibrary {
    /// Every theme: built-ins first, then the operator's own in the order they were made.
    fn all(&self) -> Vec<Arc<Theme>>;
    /// A decoded background image, or the first picture of a video, by asset id.
    fn image(&self, asset: &str) -> Option<Pixels>;
    /// Where a background video is.
    fn video(&self, _asset: &str) -> Option<PathBuf> {
        None
    }
    /// Keep `draft` as a new revision of the theme it came from, or as a new theme when it has
    /// no id yet. Returns what was kept.
    fn save(&mut self, draft: &Theme) -> Result<Arc<Theme>, String>;
    fn duplicate(&mut self, id: &str) -> Result<Arc<Theme>, String>;
    fn rename(&mut self, id: &str, name: &str) -> Result<Arc<Theme>, String>;
    fn remove(&mut self, id: &str) -> Result<(), String>;
    /// Read a theme file, and keep the image or video in it.
    fn read_file(&self, file: &Path) -> Job<Theme>;
    /// Add a theme that was read from a file.
    fn import(&mut self, theme: Theme) -> Result<Arc<Theme>, String>;
    fn export(&self, id: &str, file: &Path) -> Result<Job<()>, String>;
    /// Take in a background image and return its asset id.
    fn add_image(&mut self, file: &Path) -> Result<String, String>;
    /// Check a video or animated GIF and copy it in.
    fn add_video(&self, file: &Path) -> Job<ChosenVideo>;
    /// Play this video for the builder's canvas, or none. Called often; it must cost nothing when
    /// it is the same as before.
    fn play(&mut self, _asset: Option<&str>) {}
    /// The moving picture of the video that is playing.
    fn playing(&self, _asset: &str) -> Option<Pixels> {
        None
    }
    /// Why a video is not playing, as a sentence.
    fn video_problem(&self, _asset: &str) -> Option<String> {
        None
    }
    /// Read the saved themes again: they, or their images, have arrived from the disk.
    fn reload(&mut self) {}
    /// `wanted`, or `wanted 2`, `wanted 3`… when that name is taken.
    fn free_name(&self, wanted: &str) -> String;
}

/// No themes beyond the built-ins, and nothing can be kept.
pub struct BuiltinsOnly;

impl ThemeLibrary for BuiltinsOnly {
    fn all(&self) -> Vec<Arc<Theme>> {
        Theme::builtins().into_iter().map(Arc::new).collect()
    }
    fn image(&self, _: &str) -> Option<Pixels> {
        None
    }
    fn save(&mut self, _: &Theme) -> Result<Arc<Theme>, String> {
        Err(NOT_KEPT.into())
    }
    fn duplicate(&mut self, _: &str) -> Result<Arc<Theme>, String> {
        Err(NOT_KEPT.into())
    }
    fn rename(&mut self, _: &str, _: &str) -> Result<Arc<Theme>, String> {
        Err(NOT_KEPT.into())
    }
    fn remove(&mut self, _: &str) -> Result<(), String> {
        Err(NOT_KEPT.into())
    }
    fn read_file(&self, _: &Path) -> Job<Theme> {
        Box::new(|| Err(NOT_KEPT.into()))
    }
    fn import(&mut self, _: Theme) -> Result<Arc<Theme>, String> {
        Err(NOT_KEPT.into())
    }
    fn export(&self, _: &str, _: &Path) -> Result<Job<()>, String> {
        Err(NOT_KEPT.into())
    }
    fn add_image(&mut self, _: &Path) -> Result<String, String> {
        Err(NOT_KEPT.into())
    }
    fn add_video(&self, _: &Path) -> Job<ChosenVideo> {
        Box::new(|| Err(NOT_KEPT.into()))
    }
    fn free_name(&self, wanted: &str) -> String {
        wanted.to_owned()
    }
}

const NOT_KEPT: &str = "Themes can't be saved here.";

/// The saved themes changed: what outputs may now draw with. Drafts are never in here (OUT-80).
#[derive(Clone)]
pub struct ThemesChanged {
    pub themes: Vec<Arc<Theme>>,
    /// Decoded background images those themes use, and the first pictures of their videos, by
    /// asset id.
    pub images: Vec<(String, Pixels)>,
    /// Where their videos are, by asset id.
    pub videos: Vec<(String, PathBuf)>,
    /// Outputs drawing with the first theme id must move to the second (OUT-77).
    pub moved: Option<(String, String)>,
}
