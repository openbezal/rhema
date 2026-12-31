//! The import from the previous Rhema in the operator's words (DATA-70, DATA-71).

use std::path::Path;

use rhema_core::TranslationCode;
use rhema_store::legacy::{self, ItemStatus, LegacyError, LegacyFiles, SummaryItem};
use rhema_store::profile::Profile;
use rhema_ui::data::{SummaryKind, SummaryLine};
use rune::credentials::Credentials;

use crate::services::keys;
use crate::services::themes::old;

/// What there is on this computer.
pub struct Here<'a> {
    pub installed: &'a [TranslationCode],
    pub more_coming: bool,
    pub microphones: &'a [String],
    /// Where the pictures of themes are kept.
    pub images: &'a Path,
}

/// Imports into a new profile. The Deepgram key goes to the credential store, and only when asked.
pub fn import(
    files: &LegacyFiles,
    profile: &mut Profile,
    here: &Here,
    store: &Credentials,
    move_key: bool,
) -> Result<Vec<SummaryLine>, LegacyError> {
    let ctx = legacy::LegacyContext {
        input_devices: here.microphones,
        installed: here.installed,
        more_coming: here.more_coming,
        convert_theme: &|t| old::convert(t, here.images),
        builtin_theme: old::builtin,
    };
    let mut applied = legacy::apply(legacy::plan(files, &ctx), profile, move_key)?;
    if let Some(key) = applied.key_to_store.take() {
        let stored = keys::write(store, keys::DEEPGRAM_KEY, key.expose());
        if let Err(e) = &stored {
            tracing::warn!(target: "rhema::persist", "the Deepgram key could not be stored: {e}");
        }
        for i in applied.summary.iter_mut().filter(|i| i.field == "deepgramApiKey") {
            if stored.is_err() {
                i.status = ItemStatus::Skipped;
                i.note = "This computer’s password store refused it. Enter it in Settings.".into();
            } else {
                i.note = "Moved to this computer’s password store. The previous Rhema still has its copy; \
                          delete its data if you want that gone."
                    .into();
            }
        }
    }
    Ok(applied.summary.iter().map(|i| line(i, here.more_coming)).collect())
}

fn line(i: &SummaryItem, more_coming: bool) -> SummaryLine {
    let what = match i.field.as_str() {
        "gain" => "Microphone level",
        "autoMode" => "Auto",
        "confidenceThreshold" => "Auto confidence",
        "cooldownMs" => "Pause between verses",
        "audioDeviceId" => "Microphone",
        "deepgramApiKey" => "Deepgram key",
        "openaiApiKey" => "OpenAI key",
        "claudeApiKey" => "Claude key",
        "onboardingComplete" => "Tour",
        "sttProvider" => "Transcription",
        "translation" | "activeTranslationId" => "Translation",
        "outputs" => "Outputs",
        legacy::SETTINGS_FILE => "Settings",
        legacy::BIBLE_FILE => "Bible settings",
        legacy::THEMES_FILE => "Themes",
        other => other,
    };
    let note = match i.field.as_str() {
        "activeTranslationId" if more_coming => "Choose it when your other Bibles are here".to_owned(),
        "activeTranslationId" => "Choose it in the next step".to_owned(),
        "deepgramApiKey" if i.status == ItemStatus::Skipped && i.note.starts_with("not moved") => {
            "Not moved. Enter it in Settings.".to_owned()
        }
        _ => i.note.clone(),
    };
    let mut chars = note.chars();
    let note = chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect());
    let mut letters = what.chars();
    SummaryLine {
        what: letters.next().map_or_else(String::new, |c| c.to_uppercase().chain(letters).collect()),
        note,
        kind: match i.status {
            ItemStatus::Imported => SummaryKind::Kept,
            ItemStatus::Adjusted => SummaryKind::Changed,
            ItemStatus::Confirm => SummaryKind::Check,
            ItemStatus::Skipped => SummaryKind::Skipped,
        },
    }
}
