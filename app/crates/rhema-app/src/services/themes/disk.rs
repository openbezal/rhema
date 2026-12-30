//! Themes that outlive the app. The library works on a copy in memory, the [`Shelf`]; the saving
//! thread fills it from the profile at launch and writes it back after every change, so nothing
//! here waits for the disk. Images sit beside the profile, one file each, named by what is in them.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rhema_program::Theme;
use rhema_program::theme::SCHEMA_VERSION;
use rhema_store::write_atomic;
use serde_json::{Map, Value};

use super::file::asset_of;
use super::store::{Asset, ThemeStore};

pub const IMAGES: &str = "theme-images";
type Entry = Map<String, Value>;

#[derive(Default)]
struct Shared {
    /// Until the saved themes have been read, nothing may replace them.
    ready: bool,
    themes: Vec<Theme>,
    /// Entries that are not themes this version can read. They go back exactly as they came.
    unreadable: Vec<Entry>,
    images: HashMap<String, Asset>,
    /// Images known to be on the disk.
    on_disk: BTreeSet<String>,
    /// Changed since they were last written.
    dirty: bool,
    /// Replaced from the disk since the library last looked.
    news: bool,
}

/// The themes in memory. Clones share them.
#[derive(Clone, Default)]
pub struct Shelf(Arc<Mutex<Shared>>);

/// What there is to write: images first, so a saved theme never names one that is missing.
pub struct Unsaved {
    pub entries: Vec<Entry>,
    images: Vec<Asset>,
}

impl Shelf {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        // No panic can leave the lists half-changed.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes in the profile's themes. Returns how many could not be read and the images to load.
    pub fn fill(&self, entries: Vec<Entry>) -> (usize, Vec<String>) {
        let mut s = self.lock();
        let (mut themes, mut unreadable) = (Vec::new(), Vec::new());
        for e in entries {
            match read(&e) {
                Some(t) => themes.push(t),
                None => unreadable.push(e),
            }
        }
        if s.dirty {
            // Changed while the profile was being read: what is on screen wins.
            themes.retain(|t| s.themes.iter().all(|o| o.id != t.id));
            let newer = std::mem::take(&mut s.themes);
            themes.extend(newer);
        }
        s.themes = themes;
        s.unreadable = unreadable;
        (s.ready, s.news) = (true, true);
        let wanted: BTreeSet<_> = s
            .themes
            .iter()
            .filter_map(asset_of)
            .map(str::to_owned)
            .collect();
        (
            s.unreadable.len(),
            wanted
                .into_iter()
                .filter(|id| !s.images.contains_key(id))
                .collect(),
        )
    }

    /// There is nothing to read, or it cannot be read; the operator can still make themes.
    pub fn open_empty(&self) {
        self.lock().ready = true;
    }

    pub fn unsaved(&self) -> Option<Unsaved> {
        let mut s = self.lock();
        if !std::mem::take(&mut s.dirty) {
            return None;
        }
        let mut entries = s.unreadable.clone();
        entries.extend(
            s.themes
                .iter()
                .filter_map(|t| match serde_json::to_value(t) {
                    Ok(Value::Object(m)) => Some(m),
                    _ => None,
                }),
        );
        let images = s
            .themes
            .iter()
            .filter_map(asset_of)
            .filter(|id| !s.on_disk.contains(*id));
        let images = images.filter_map(|id| s.images.get(id).cloned()).collect();
        Some(Unsaved { entries, images })
    }

    /// A write failed: the next one takes everything again.
    pub fn not_saved(&self) {
        self.lock().dirty = true;
    }

    /// Writes the images of `u` that are not on the disk yet.
    pub fn write_images(&self, dir: &Path, u: &Unsaved) -> std::io::Result<()> {
        for a in &u.images {
            std::fs::create_dir_all(dir)?;
            write_atomic(&dir.join(&a.id), &a.bytes)?;
            self.lock().on_disk.insert(a.id.clone());
        }
        Ok(())
    }

    /// Reads and decodes `ids`, which takes a while for large ones. Returns how many are missing or
    /// damaged; their themes keep naming them, so putting the file back brings them back.
    pub fn read_images(&self, dir: &Path, ids: &[String]) -> usize {
        let mut missing = 0;
        for id in ids {
            let found = image_file(dir, id)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| Asset::new(b).ok());
            match found.filter(|a| a.id == *id) {
                Some(a) => {
                    let mut s = self.lock();
                    s.on_disk.insert(id.clone());
                    s.images.insert(id.clone(), a);
                }
                None => missing += 1,
            }
        }
        missing
    }
}

/// An image's file. Ids come from files, so one that is not a plain hash names nothing.
fn image_file(dir: &Path, id: &str) -> Option<PathBuf> {
    (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| dir.join(id))
}

/// `None` for anything this version cannot keep without losing part of it.
fn read(e: &Entry) -> Option<Theme> {
    let version = e.get("schema_version")?.as_u64()?;
    if version > u64::from(SCHEMA_VERSION) {
        return None;
    }
    serde_json::from_value(Value::Object(e.clone())).ok()
}

/// The library's end of the [`Shelf`].
pub struct DiskStore(pub Shelf);

impl ThemeStore for DiskStore {
    fn load(&self) -> Vec<Theme> {
        let mut s = self.0.lock();
        s.news = false;
        s.themes.clone()
    }

    fn save(&mut self, themes: &[Arc<Theme>]) -> Result<(), String> {
        let mut s = self.0.lock();
        if !s.ready || s.news {
            return Err("Your themes are still being opened. Try again in a moment.".into());
        }
        s.themes = themes.iter().map(|t| (**t).clone()).collect();
        s.dirty = true;
        Ok(())
    }

    fn asset(&self, id: &str) -> Option<Asset> {
        self.0.lock().images.get(id).cloned()
    }

    /// Kept in memory; written once a saved theme uses it.
    fn add_asset(&mut self, asset: Asset) -> Result<(), String> {
        self.0.lock().images.insert(asset.id.clone(), asset);
        Ok(())
    }
}
