//! Where output settings are kept between runs. Kept in memory until storage implements this.

use rhema_core::OutputSettings;

/// Loads and saves output settings. What outputs are doing is never saved (OUT-65).
pub trait SettingsStore {
    fn load(&self) -> OutputSettings;
    /// Called on the UI thread after every change: hand the settings over, do not write here.
    fn save(&mut self, settings: &OutputSettings);
}

#[derive(Default)]
pub struct MemoryStore(pub OutputSettings);

impl SettingsStore for MemoryStore {
    fn load(&self) -> OutputSettings {
        self.0.clone()
    }
    fn save(&mut self, settings: &OutputSettings) {
        self.0 = settings.clone();
    }
}
