//! A newer Rhema: found and brought in by itself, put in place only when the operator says so, and
//! never during a service (REL-43).

use crate::AppState;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// This Rhema can't update itself: not installed as an app, or with nowhere to look.
    #[default]
    Off,
    /// Nothing is known yet.
    Rest,
    Looking,
    Latest,
    Getting { version: String, have: u64, all: u64 },
    /// Here and checked; a restart puts it in place.
    Ready(String),
    Restarting,
    /// This copy can't be replaced where it is, so the new one has to be downloaded by hand.
    ByHand(String),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateRequest {
    Look,
    /// Restart into the new version, or open its download when it can't be put in place.
    Install,
    /// Whether to leave the internet alone: a service is going on.
    Quiet(bool),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateUi {
    pub stage: Stage,
    quiet: bool,
    told: bool,
}

/// Why Rhema must not restart now.
fn in_the_way(s: &AppState) -> Option<&'static str> {
    if s.core.on_air {
        Some("Rhema is live. Turn LIVE off first, then update.")
    } else if s.listening.bar.is_running() {
        Some("Rhema is listening. Press Stop first, then update.")
    } else if s.themes.builder.as_ref().is_some_and(crate::themes::Builder::is_dirty) {
        Some("Save the theme you are changing first, then update.")
    } else if s.songs.editing().is_some_and(crate::songs::Editor::changed) {
        Some("Save the song you are changing first, then update.")
    } else {
        None
    }
}

fn service_on(s: &AppState) -> bool {
    s.core.on_air || s.listening.bar.is_running()
}

/// The version the Update button at the top offers. It stays away during a service.
pub fn offered(s: &AppState) -> Option<&str> {
    match &s.update.stage {
        Stage::Ready(v) | Stage::ByHand(v) if !service_on(s) => Some(v),
        _ => None,
    }
}

/// Settings \u{203a} About \u{203a} Check for updates.
pub fn look(s: &mut AppState) {
    if matches!(s.update.stage, Stage::Rest | Stage::Latest | Stage::Failed(_)) {
        s.update.stage = Stage::Looking;
        s.services.effects.update_app(UpdateRequest::Look);
    }
}

pub fn install(s: &mut AppState) {
    match (&s.update.stage, in_the_way(s)) {
        (Stage::Ready(_), Some(why)) => s.toast(why),
        (Stage::Ready(_), None) => {
            s.update.stage = Stage::Restarting;
            s.services.effects.update_app(UpdateRequest::Install);
        }
        (Stage::ByHand(_), _) => s.services.effects.update_app(UpdateRequest::Install),
        _ => {}
    }
}

/// The service's news.
pub fn receive(s: &mut AppState, stage: Stage) {
    if let Stage::Failed(why) = &stage
        && s.update.stage == Stage::Restarting
    {
        s.toast(why.clone());
    }
    s.update.stage = stage;
}

/// Tells the service when a service starts or ends, and the operator once about a new version.
pub(crate) fn poll(s: &mut AppState) -> bool {
    // Also when Rhema can't update itself: the list of singers keeps itself up to date too.
    let quiet = service_on(s);
    if s.update.quiet != quiet {
        s.update.quiet = quiet;
        s.services.effects.update_app(UpdateRequest::Quiet(quiet));
    }
    if s.update.stage == Stage::Off {
        return false;
    }
    if s.update.told || s.ui.toast.is_some() || s.setup.open {
        return false;
    }
    let Some(v) = offered(s) else { return false };
    let news = format!("Rhema {v} is ready. Press Update when it suits you.");
    s.update.told = true;
    s.toast(news);
    true
}
