//! Getting everything Rhema needs the first time it is opened, and later updates. The service does
//! the work and tells the desk how far it is; nobody has to wait for it.

use crate::AppState;

/// What is being brought in, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Bibles,
    Hymnals,
    Suggestions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// This Rhema has nowhere to get anything from.
    #[default]
    Off,
    /// Nothing is going on.
    Rest,
    Looking,
    Getting(Part),
    /// Making the Bibles ready to search.
    Preparing,
    /// It goes on by itself when the internet is back.
    Offline,
    Failed(String),
}

/// How much of one part is here, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amount {
    pub have: u64,
    pub all: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupUi {
    pub stage: Stage,
    /// Bibles, hymnals, suggestions.
    pub parts: [Amount; 3],
    /// The first-time screen is showing.
    pub open: bool,
    /// The last update that was finished: its version and day.
    pub version: Option<(u32, String)>,
}

impl SetupUi {
    pub fn busy(&self) -> bool {
        matches!(self.stage, Stage::Looking | Stage::Getting(_) | Stage::Preparing)
    }

    pub fn total(&self) -> Amount {
        self.parts.iter().fold(Amount::default(), |t, p| Amount { have: t.have + p.have, all: t.all + p.all })
    }
}

/// Settings › Bibles and hymnals › Update.
pub fn update(s: &mut AppState) {
    if !s.setup.busy() {
        s.setup.stage = Stage::Looking;
        s.setup.parts = Default::default();
        s.services.effects.update_library();
    }
}

/// "Start using Rhema": the rest goes on in the background.
pub fn close(s: &mut AppState) {
    s.setup.open = false;
}

/// Everything is here.
pub fn finished(s: &mut AppState, version: u32, date: String, new: bool) {
    s.setup.stage = Stage::Rest;
    s.setup.version = Some((version, date));
    if !s.setup.open {
        s.toast(if new { "Everything is ready" } else { "Everything is up to date" });
    }
}
