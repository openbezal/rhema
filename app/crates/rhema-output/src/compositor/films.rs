//! The compositor's side of moving backgrounds: which are wanted, and one set of pictures a turn,
//! so that every Look drawn in it is at the same moment.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use rhema_program::theme::Background;
use rhema_program::{Backdrop, BackgroundImage, ProgramScene};
use rune::Pixels;

use super::mailbox::Desired;
use super::Shared;
use crate::pixels_sink::MONITOR_GAP;
use crate::video::{FULL_RATE, VideoProblem};

#[derive(Default)]
pub(super) struct Films {
    /// What each video in use shows now. The same `Pixels` throughout, so its place on the
    /// graphics device is used again for every picture.
    screens: HashMap<String, (Pixels, u64)>,
}

impl Films {
    /// Say what is wanted, then take the newest pictures.
    pub fn update(&mut self, shared: &Shared, want: &Desired) {
        let mut files: BTreeMap<&str, bool> = BTreeMap::new();
        for b in &want.bindings {
            let key = &b.look;
            let Some(theme) = want.themes.get(&key.theme) else { continue };
            let Some(asset) = theme.background.video() else { continue };
            // The words make no difference to whether the background shows.
            let backdrop = ProgramScene::derive(&key.state(&want.state), theme, &key.spec(), None, 0).backdrop;
            *files.entry(asset).or_insert(false) |= backdrop == Backdrop::Theme && (want.watched || b.sink.full_rate());
        }
        let gap = if want.bindings.iter().any(|b| b.sink.full_rate()) { FULL_RATE } else { MONITOR_GAP };
        // A file with no known place is looked for where it cannot be, and reported missing.
        let path = |a: &str| want.videos.get(a).map_or(Path::new(""), |p| p.as_path());
        shared.films.set(gap, files.iter().map(|(a, on)| (*a, path(a), *on)));
        self.screens.retain(|a, _| files.contains_key(a.as_str()));
        for asset in files.into_keys() {
            match shared.films.picture(asset) {
                Some(new) => {
                    let (px, step) = self.screens.entry(asset.to_owned()).or_default();
                    if *step != new.step {
                        px.set_shared(new.picture.width, new.picture.height, new.picture.rgba);
                        *step = new.step;
                    }
                }
                None => {
                    self.screens.remove(asset);
                }
            }
        }
    }

    /// What to draw behind `scene`. A video that has not started shows its first picture, and one
    /// that cannot play shows the theme's fallback colour.
    pub fn background(&self, shared: &Shared, want: &Desired, scene: &ProgramScene) -> Option<BackgroundImage> {
        if scene.backdrop != Backdrop::Theme {
            return None;
        }
        let asset = scene.theme.background.asset()?;
        let still = || want.images.get(asset).map(|px| (px.clone(), 0));
        let (pixels, step) = match &scene.theme.background {
            Background::Video { .. } => match self.screens.get(asset) {
                Some(s) => s.clone(),
                None if matches!(shared.films.problem(asset), Some(VideoProblem::Missing | VideoProblem::Unplayable)) => return None,
                None => still()?,
            },
            _ => still()?,
        };
        Some(BackgroundImage { asset: asset.to_owned(), pixels, step })
    }
}

/// The first theme in use whose video is not playing as it should.
pub(super) fn problem(shared: &Shared) -> Option<(String, VideoProblem)> {
    let want = shared.mail.latest();
    want.looks().iter().find_map(|k| {
        let theme = want.themes.get(&k.theme)?;
        Some((theme.name.clone(), shared.films.problem(theme.background.video()?)?))
    })
}
