//! The seam between the Themes screen and wherever themes are kept (`rhema-app`'s
//! `services/themes`). Every error is a sentence for the operator.

use std::path::Path;
use std::sync::Arc;

use rhema_program::Theme;
use rune::Pixels;

pub trait ThemeLibrary {
    /// Every theme: built-ins first, then the operator's own in the order they were made.
    fn all(&self) -> Vec<Arc<Theme>>;
    /// A decoded background image by asset id.
    fn image(&self, asset: &str) -> Option<Pixels>;
    /// Keep `draft` as a new revision of the theme it came from, or as a new theme when it has
    /// no id yet. Returns what was kept.
    fn save(&mut self, draft: &Theme) -> Result<Arc<Theme>, String>;
    fn duplicate(&mut self, id: &str) -> Result<Arc<Theme>, String>;
    fn rename(&mut self, id: &str, name: &str) -> Result<Arc<Theme>, String>;
    fn remove(&mut self, id: &str) -> Result<(), String>;
    fn import(&mut self, file: &Path) -> Result<Arc<Theme>, String>;
    fn export(&self, id: &str, file: &Path) -> Result<(), String>;
    /// Take in a background image and return its asset id.
    fn add_image(&mut self, file: &Path) -> Result<String, String>;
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
    fn import(&mut self, _: &Path) -> Result<Arc<Theme>, String> {
        Err(NOT_KEPT.into())
    }
    fn export(&self, _: &str, _: &Path) -> Result<(), String> {
        Err(NOT_KEPT.into())
    }
    fn add_image(&mut self, _: &Path) -> Result<String, String> {
        Err(NOT_KEPT.into())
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
    /// Decoded background images those themes use, by asset id.
    pub images: Vec<(String, Pixels)>,
    /// Outputs drawing with the first theme id must move to the second (OUT-77).
    pub moved: Option<(String, String)>,
}
