//! Themes that outlive the app. The library works on a copy in memory, the [`Shelf`]; the saving
//! thread fills it from the profile at launch and writes it back after every change, so nothing
//! here waits for the disk. Images and videos sit beside the profile, one file each, named by what
//! is in them.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rhema_program::Theme;
use rhema_program::theme::{Background, NEWEST_SCHEMA};
use rhema_store::write_atomic;
use serde_json::{Map, Value};

use super::films::{self, Film};
use super::store::{Asset, Assets, ThemeStore};

pub const IMAGES: &str = "theme-images";
pub const VIDEOS: &str = "theme-videos";
type Entry = Map<String, Value>;

#[derive(Default)]
struct Shared {
    /// Until the saved themes have been read, nothing may replace them.
    ready: bool,
    themes: Vec<Theme>,
    /// Entries that are not themes this version can read. They go back exactly as they came.
    unreadable: Vec<Entry>,
    images: HashMap<String, Asset>,
    films: HashMap<String, Film>,
    /// Where videos are kept.
    folder: PathBuf,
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

/// Images and videos that could not be found or read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    pub images: usize,
    pub videos: usize,
}

/// The image `t` draws.
fn image_of(t: &Theme) -> Option<&str> {
    if t.background.video().is_some() { None } else { t.background.asset() }
}

impl Shelf {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        // No panic can leave the lists half-changed.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes in the profile's themes from the data folder `dir`. Returns how many could not be read,
    /// and the images and videos to look at.
    pub fn fill(&self, dir: &Path, entries: Vec<Entry>) -> (usize, Vec<String>) {
        let videos: HashMap<String, PathBuf> = films::stored(&dir.join(VIDEOS)).into_iter().collect();
        let mut s = self.lock();
        s.folder = dir.join(VIDEOS);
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
            .filter_map(|t| t.background.asset())
            .map(str::to_owned)
            .collect();
        // Videos can play at once: finding them takes no reading.
        let found: Vec<(String, PathBuf)> = s
            .themes
            .iter()
            .filter_map(|t| {
                let (id, source) = video_of(t)?;
                let path = videos.get(id).cloned().or_else(|| source.map(PathBuf::from));
                Some((id.to_owned(), path?))
            })
            .collect();
        for (id, path) in found {
            s.films.entry(id).or_insert(Film { path, first: None });
        }
        (
            s.unreadable.len(),
            wanted
                .into_iter()
                .filter(|id| !s.images.contains_key(id) && s.films.get(id).is_none_or(|f| f.first.is_none()))
                .collect(),
        )
    }

    /// There is nothing to read, or it cannot be read; the operator can still make themes.
    pub fn open_empty(&self, dir: &Path) {
        let mut s = self.lock();
        s.folder = dir.join(VIDEOS);
        s.ready = true;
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
            .filter_map(image_of)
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

    /// Reads and decodes the images among `ids` and the first pictures of the videos, which takes
    /// a while for large ones. Returns how many are missing or damaged; their themes keep naming
    /// them, so putting the file back brings them back.
    pub fn read_assets(&self, dir: &Path, ids: &[String]) -> Missing {
        let mut missing = Missing::default();
        let is_video = |id: &String| self.lock().themes.iter().any(|t| t.background.video() == Some(id));
        let (videos, images): (Vec<&String>, Vec<&String>) = ids.iter().partition(|id| is_video(id));
        for id in images {
            let found = image_file(dir, id)
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| Asset::new(b).ok());
            match found.filter(|a| a.id == *id) {
                Some(a) => {
                    let mut s = self.lock();
                    s.on_disk.insert(id.clone());
                    s.images.insert(id.clone(), a);
                }
                None => missing.images += 1,
            }
        }
        for id in videos {
            self.copy_again(id);
            let first = self.film(id).and_then(|f| films::first(&f.path).ok());
            match (first, self.lock().films.get_mut(id)) {
                (Some(px), Some(f)) => f.first = Some(px),
                _ => missing.videos += 1,
            }
        }
        missing
    }

    /// There was no room to copy this video when it was chosen. There may be now.
    fn copy_again(&self, id: &str) {
        let source = self.lock().themes.iter().filter_map(video_of).find(|v| v.0 == id).and_then(|v| v.1.map(PathBuf::from));
        let Some(source) = source else { return };
        // It must still be the same video.
        let stored = self.film(id).is_some_and(|f| f.path != source);
        if !stored && films::take_in(&source, self).ok().is_none_or(|v| v.source.is_some() || v.asset != id) {
            return;
        }
        let mut s = self.lock();
        for t in &mut s.themes {
            if let Background::Video { asset, source, .. } = &mut t.background
                && asset == id
            {
                *source = None;
            }
        }
        (s.dirty, s.news) = (true, true);
    }
}

/// The video `t` plays, and the operator's own file if there was no room for a copy.
fn video_of(t: &Theme) -> Option<(&str, Option<&str>)> {
    match &t.background {
        Background::Video { asset, source, .. } if !asset.is_empty() => Some((asset, source.as_deref())),
        _ => None,
    }
}

impl Assets for Shelf {
    fn image(&self, id: &str) -> Option<Asset> {
        self.lock().images.get(id).cloned()
    }
    /// Kept in memory; written once a saved theme uses it.
    fn add_image(&self, asset: Asset) {
        self.lock().images.insert(asset.id.clone(), asset);
    }
    fn film(&self, id: &str) -> Option<Film> {
        self.lock().films.get(id).cloned()
    }
    fn add_film(&self, id: &str, film: Film) {
        self.lock().films.insert(id.to_owned(), film);
    }
    fn folder(&self) -> PathBuf {
        self.lock().folder.clone()
    }
}

pub fn is_hash(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An image's file. Ids come from files, so one that is not a plain hash names nothing.
fn image_file(dir: &Path, id: &str) -> Option<PathBuf> {
    is_hash(id).then(|| dir.join(id))
}

/// `None` for anything this version cannot keep without losing part of it.
fn read(e: &Entry) -> Option<Theme> {
    let version = e.get("schema_version")?.as_u64()?;
    if version > u64::from(NEWEST_SCHEMA) {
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

    fn assets(&self) -> Arc<dyn Assets> {
        Arc::new(self.0.clone())
    }
}
