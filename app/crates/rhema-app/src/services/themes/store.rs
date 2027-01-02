//! What the theme library needs from wherever themes and their images are kept, and the store that
//! keeps them only while the app runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use rhema_program::Theme;
use rune::{ImageLimits, Pixels};
use sha2::{Digest, Sha256};

use super::films::Film;

pub const MAX_BYTES: usize = 50 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
/// Images are kept decoded at the largest output size.
const DECODE: (u32, u32) = (3840, 2160);

/// A background image, named by what is in it (OUT-75).
#[derive(Clone)]
pub struct Asset {
    pub id: String,
    pub bytes: Arc<[u8]>,
    pub pixels: Pixels,
}

impl Asset {
    /// Check and decode an image file's bytes.
    pub fn new(bytes: Vec<u8>) -> Result<Asset, String> {
        if bytes.len() > MAX_BYTES {
            return Err("This image is over 50 MB. Choose a smaller one.".into());
        }
        let limits = ImageLimits::new()
            .with_max_encoded_bytes(MAX_BYTES as u64)
            .with_max_source_side(MAX_SIDE)
            .with_max_source_pixels(MAX_SIDE as u64 * MAX_SIDE as u64)
            .with_max_source_alloc(MAX_SIDE as u64 * MAX_SIDE as u64 * 4)
            .with_first_frame_only(true);
        let (w, h, rgba) = rune::raster_rgba_contain(&bytes, DECODE.0, DECODE.1, limits)
            .map_err(|_| "This image can't be used. Choose a PNG, JPEG or WebP up to 8192 pixels wide.".to_owned())?;
        let id = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        Ok(Asset { id, bytes: bytes.into(), pixels: Pixels::from_rgba(w, h, rgba) })
    }
}

/// The images and videos of themes. Shared with threads that read and copy files, so each call
/// is short and none waits for the disk.
pub trait Assets: Send + Sync {
    fn image(&self, id: &str) -> Option<Asset>;
    fn add_image(&self, asset: Asset);
    fn film(&self, id: &str) -> Option<Film>;
    fn add_film(&self, id: &str, film: Film);
    /// Where videos are kept.
    fn folder(&self) -> PathBuf;
}

/// Loading and saving. A failed write must leave what was there.
pub trait ThemeStore {
    /// The operator's own themes, in the order they were made.
    fn load(&self) -> Vec<Theme>;
    fn save(&mut self, themes: &[Arc<Theme>]) -> Result<(), String>;
    fn assets(&self) -> Arc<dyn Assets>;
}

/// Themes for as long as the app runs.
#[derive(Default)]
pub struct MemoryStore {
    themes: Vec<Theme>,
    assets: Arc<MemoryAssets>,
}

struct MemoryAssets(Mutex<(HashMap<String, Asset>, HashMap<String, Film>)>, PathBuf);

impl Default for MemoryAssets {
    fn default() -> Self {
        MemoryAssets(Mutex::default(), std::env::temp_dir().join(format!("rhema-videos-{}", uuid::Uuid::new_v4())))
    }
}
/// Videos are too large for memory even here; their files go when the themes do.
impl Drop for MemoryAssets {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

impl Assets for MemoryAssets {
    fn image(&self, id: &str) -> Option<Asset> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0.get(id).cloned()
    }
    fn add_image(&self, asset: Asset) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0.insert(asset.id.clone(), asset);
    }
    fn film(&self, id: &str) -> Option<Film> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).1.get(id).cloned()
    }
    fn add_film(&self, id: &str, film: Film) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).1.insert(id.to_owned(), film);
    }
    fn folder(&self) -> PathBuf {
        self.1.clone()
    }
}

impl ThemeStore for MemoryStore {
    fn load(&self) -> Vec<Theme> {
        self.themes.clone()
    }
    fn save(&mut self, themes: &[Arc<Theme>]) -> Result<(), String> {
        self.themes = themes.iter().map(|t| (**t).clone()).collect();
        Ok(())
    }
    fn assets(&self) -> Arc<dyn Assets> {
        self.assets.clone()
    }
}
