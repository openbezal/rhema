//! The theme library: built-ins plus the operator's own, over a [`ThemeStore`]: [`disk`] for real
//! runs, [`MemoryStore`] for demos.

pub mod demo;
pub mod disk;
mod file;
mod films;
pub mod old;
mod player;
mod store;
#[cfg(test)]
mod tests;
mod zip;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rhema_program::Theme;
use rhema_output::Videos;
use rhema_ui::themes::{ChosenVideo, Job, ThemeLibrary};
use rune::Pixels;

use player::Player;
pub use store::{MemoryStore, ThemeStore};

const MAX_NAME: usize = 60;
/// The most `rhema-store`'s themes document holds.
const MAX_THEMES: usize = 1000;
const GONE: &str = "That theme isn't here any more.";
const READ_ONLY: &str = "Built-in themes can't be changed.";

pub struct Library<S> {
    store: S,
    player: Player,
    built_in: Vec<Arc<Theme>>,
    own: Vec<Arc<Theme>>,
}

impl<S: ThemeStore> Library<S> {
    /// `videos` is the one the outputs use, so that a video is only ever decoded once.
    pub fn new(store: S, videos: Videos) -> Self {
        let mut lib = Library {
            player: Player::new(videos),
            built_in: Theme::builtins().into_iter().map(Arc::new).collect(),
            own: Vec::new(),
            store,
        };
        lib.read();
        lib
    }

    fn read(&mut self) {
        self.own.clear();
        for t in self.store.load() {
            // A stored theme may come from an older version or a damaged file.
            let mut t = Theme {
                builtin: false,
                ..t.sanitized()
            };
            if t.id.is_empty() || self.get(&t.id).is_some() {
                t.id = new_id();
            }
            t.name = self.unique(&t.name, &t.id);
            self.own.push(Arc::new(t));
        }
    }

    fn get(&self, id: &str) -> Option<&Arc<Theme>> {
        self.built_in.iter().chain(&self.own).find(|t| t.id == id)
    }

    /// Whether a theme other than `id` has this name. Themes are chosen by name elsewhere, so
    /// two may not share one, whatever the case.
    fn taken(&self, name: &str, id: &str) -> bool {
        self.built_in.iter().chain(&self.own).any(|t| t.id != id && t.name.to_lowercase() == name.to_lowercase())
    }

    fn unique(&self, wanted: &str, id: &str) -> String {
        let wanted: String = match wanted.trim() {
            "" => "Theme".into(),
            w => w.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect(),
        };
        if !self.taken(&wanted, id) {
            return wanted;
        }
        // "Easter 2" is followed by "Easter 3", not "Easter 2 2".
        let stem = match wanted.rsplit_once(' ') {
            Some((stem, n)) if n.parse::<u32>().is_ok() => stem,
            _ => &wanted,
        };
        (2u32..).map(|n| format!("{stem} {n}")).find(|n| !self.taken(n, id)).unwrap_or_default()
    }

    /// The name an operator typed, or why it can't be used.
    fn checked_name(&self, name: &str, id: &str) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the theme a name first.".into());
        }
        if name.chars().count() > MAX_NAME {
            return Err(format!("Theme names can be up to {MAX_NAME} letters long."));
        }
        if self.taken(name, id) {
            return Err(format!("There is already a theme called {name}."));
        }
        Ok(name.to_owned())
    }

    fn own_index(&self, id: &str) -> Result<usize, String> {
        match self.own.iter().position(|t| t.id == id) {
            Some(i) => Ok(i),
            None if self.built_in.iter().any(|t| t.id == id) => Err(READ_ONLY.into()),
            None => Err(GONE.into()),
        }
    }

    /// Store `next` as the operator's themes; what is in use only changes once that worked.
    fn keep(&mut self, next: Vec<Arc<Theme>>) -> Result<(), String> {
        self.store.save(&next)?;
        self.own = next;
        Ok(())
    }

    fn add(&mut self, t: Theme) -> Result<Arc<Theme>, String> {
        if self.own.len() >= MAX_THEMES {
            return Err(format!("There is room for {MAX_THEMES} themes. Delete one first."));
        }
        let t = Arc::new(Theme { id: new_id(), rev: 1, builtin: false, schema_version: t.schema(), ..t.sanitized() });
        let mut next = self.own.clone();
        next.push(t.clone());
        self.keep(next)?;
        Ok(t)
    }

    fn replace(&mut self, at: usize, t: Theme) -> Result<Arc<Theme>, String> {
        let t = Arc::new(Theme { rev: self.own[at].rev + 1, builtin: false, schema_version: t.schema(), ..t.sanitized() });
        let mut next = self.own.clone();
        next[at] = t.clone();
        self.keep(next)?;
        Ok(t)
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl<S: ThemeStore> ThemeLibrary for Library<S> {
    fn all(&self) -> Vec<Arc<Theme>> {
        self.built_in.iter().chain(&self.own).cloned().collect()
    }

    fn image(&self, asset: &str) -> Option<Pixels> {
        let assets = self.store.assets();
        assets.image(asset).map(|a| a.pixels).or_else(|| assets.film(asset)?.first)
    }

    fn video(&self, asset: &str) -> Option<PathBuf> {
        self.store.assets().film(asset).map(|f| f.path)
    }

    fn save(&mut self, draft: &Theme) -> Result<Arc<Theme>, String> {
        let name = self.checked_name(&draft.name, &draft.id)?;
        let t = Theme { name, ..draft.clone() };
        if draft.id.is_empty() { self.add(t) } else { self.replace(self.own_index(&draft.id)?, t) }
    }

    fn duplicate(&mut self, id: &str) -> Result<Arc<Theme>, String> {
        let t = self.get(id).cloned().ok_or(GONE)?;
        let name = self.unique(&format!("{} copy", t.name), "");
        self.add(Theme { name, ..(*t).clone() })
    }

    fn rename(&mut self, id: &str, name: &str) -> Result<Arc<Theme>, String> {
        let at = self.own_index(id)?;
        let name = self.checked_name(name, id)?;
        // A name is not drawn, so the revision stays and no output redraws.
        let t = Arc::new(Theme { name, ..(*self.own[at]).clone() });
        let mut next = self.own.clone();
        next[at] = t.clone();
        self.keep(next)?;
        Ok(t)
    }

    fn remove(&mut self, id: &str) -> Result<(), String> {
        let at = self.own_index(id)?;
        let mut next = self.own.clone();
        next.remove(at);
        self.keep(next)
    }

    fn read_file(&self, file: &Path) -> Job<Theme> {
        let (assets, file) = (self.store.assets(), file.to_owned());
        Box::new(move || file::read(&file, &*assets))
    }

    fn import(&mut self, t: Theme) -> Result<Arc<Theme>, String> {
        if let Some(v) = t.background.video() {
            self.player.retry(v);
        }
        let name = self.unique(&t.name, "");
        self.add(Theme { name, ..t })
    }

    fn export(&self, id: &str, file: &Path) -> Result<Job<()>, String> {
        let (t, assets, file) = (self.get(id).ok_or(GONE)?.clone(), self.store.assets(), file.to_owned());
        Ok(Box::new(move || file::write(&t, &*assets, &file)))
    }

    fn add_image(&mut self, path: &Path) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(|_| "The image could not be opened.".to_owned())?;
        let asset = store::Asset::new(bytes)?;
        let id = asset.id.clone();
        self.store.assets().add_image(asset);
        Ok(id)
    }

    fn add_video(&self, file: &Path) -> Job<ChosenVideo> {
        let (assets, file, player) = (self.store.assets(), file.to_owned(), self.player.videos());
        Box::new(move || films::take_in(&file, &*assets).inspect(|v| player.retry(&v.asset)))
    }

    fn play(&mut self, asset: Option<&str>) {
        let assets = self.store.assets();
        self.player.play(asset, |a| assets.film(a));
    }

    fn playing(&self, asset: &str) -> Option<Pixels> {
        self.player.picture(asset)
    }

    fn video_problem(&self, asset: &str) -> Option<String> {
        self.player.problem(asset)
    }

    fn reload(&mut self) {
        self.read();
    }

    fn free_name(&self, wanted: &str) -> String {
        self.unique(wanted, "")
    }
}
