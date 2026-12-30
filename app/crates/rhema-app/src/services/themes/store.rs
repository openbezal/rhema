//! Where saved themes and their images are kept. `rhema-store`'s themes document takes the
//! place of [`MemoryStore`] when storage is wired in.

use std::collections::HashMap;
use std::sync::Arc;

use rhema_program::Theme;
use rune::{ImageLimits, Pixels};
use sha2::{Digest, Sha256};

const MAX_BYTES: usize = 50 * 1024 * 1024;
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

/// Loading and saving. A failed write must leave what was there.
pub trait ThemeStore {
    /// The operator's own themes, in the order they were made.
    fn load(&self) -> Vec<Theme>;
    fn save(&mut self, themes: &[Arc<Theme>]) -> Result<(), String>;
    fn asset(&self, id: &str) -> Option<Asset>;
    fn add_asset(&mut self, asset: Asset) -> Result<(), String>;
}

/// Themes for as long as the app runs.
#[derive(Default)]
pub struct MemoryStore {
    themes: Vec<Theme>,
    assets: HashMap<String, Asset>,
}

impl ThemeStore for MemoryStore {
    fn load(&self) -> Vec<Theme> {
        self.themes.clone()
    }
    fn save(&mut self, themes: &[Arc<Theme>]) -> Result<(), String> {
        self.themes = themes.iter().map(|t| (**t).clone()).collect();
        Ok(())
    }
    fn asset(&self, id: &str) -> Option<Asset> {
        self.assets.get(id).cloned()
    }
    fn add_asset(&mut self, asset: Asset) -> Result<(), String> {
        self.assets.insert(asset.id.clone(), asset);
        Ok(())
    }
}
