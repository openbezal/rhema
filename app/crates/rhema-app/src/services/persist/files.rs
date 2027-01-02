//! Files the operator saves and opens: preferences, what is left of unreadable settings, and
//! diagnostics. Nothing here writes a secret.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rhema_core::TranslationCode;
use rhema_diag::{DiagnosticsInput, build_bundle, collect_logs, export::DEFAULT_WINDOW};
use rhema_store::clock;
use rhema_store::documents::{Document, PreferencesDocument, read_document_file};
use rhema_store::profile::{self, Profile, Snapshot};
use rhema_store::restore::{self, Preconditions};
use rhema_store::sections::{self, BibleSection, Section, TranslationSelection};
use rhema_store::{write_atomic, write_json_document};
use rhema_ui::data::{DataEvent, ImportReady};
use serde_json::Value;

use super::sessions::VERSION;
use crate::services::Emit;
use crate::services::keys::{self, KeyStore};

fn write_preferences(snap: &Snapshot, path: &Path) -> Result<(), String> {
    let doc = PreferencesDocument::from_profile(snap, VERSION, &clock::now()).map_err(|e| e.to_string())?;
    let bytes = doc.to_json().map_err(|e| e.to_string())?;
    write_json_document(path, &bytes).map_err(|e| e.to_string())
}

/// `primary` stands in when no translation was ever saved.
pub fn export_preferences(profile: &Profile, primary: Option<&TranslationCode>, path: &Path) -> Result<(), String> {
    let mut snap = profile.read().map_err(|e| e.to_string())?;
    name_translation(&mut snap, primary);
    write_preferences(&snap, path)
}

/// "Export what I can": the sections of an unreadable profile that still make sense, as a
/// preferences file Rhema can import.
pub fn export_readable(profile: &Path, primary: Option<&TranslationCode>, path: &Path) -> Result<(), String> {
    let mut sections = profile::salvage(profile);
    sections.retain(|s, map| sections::validate(*s, map).is_ok());
    if ![Section::Settings, Section::Bible, Section::Themes].iter().any(|s| sections.contains_key(s)) {
        return Err("nothing in the settings file could be read".into());
    }
    let mut snap = Snapshot { revision: 0, sections };
    name_translation(&mut snap, primary);
    write_preferences(&snap, path)
}

fn name_translation(snap: &mut Snapshot, primary: Option<&TranslationCode>) {
    let mut bible: BibleSection = snap.typed(Section::Bible).unwrap_or_default();
    if let (None, Some(code)) = (&bible.translation_selection, primary) {
        bible.translation_selection =
            Some(TranslationSelection { version: 1, primary: code.to_string(), secondary: None });
        if let Ok(map) = sections::encode(Section::Bible, &bible) {
            snap.sections.insert(Section::Bible, map);
        }
    }
}

pub enum Imported {
    Preferences,
    Themes(usize),
    /// The file's translation is not installed; the operator must name one that is (DATA-64).
    NeedsPrimary(String),
}

pub fn import(
    profile: &mut Profile,
    path: &Path,
    installed: &[TranslationCode],
    primary: Option<TranslationCode>,
    ready: ImportReady,
) -> Result<Imported, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let rev = profile.revision().map_err(|e| text(&e))?;
    match read_document_file(path).map_err(|e| text(&e))? {
        Document::Session(_) => Err("this is a session, not settings".into()),
        Document::Themes(t) => {
            restore::import_themes(profile, rev, &t.themes).map_err(|e| text(&e))?;
            Ok(Imported::Themes(t.themes.len()))
        }
        Document::Preferences(doc) => {
            let mut staged = restore::stage(*doc, installed);
            if let Some(code) = primary {
                staged.pick_primary(code).map_err(|e| text(&e))?;
            }
            if staged.needs_pick() {
                let from = staged.primary.from.as_ref().map(ToString::to_string).unwrap_or_default();
                return Ok(Imported::NeedsPrimary(from));
            }
            let pre = Preconditions {
                transcription_stopped: ready.stopped,
                live_off: ready.off_air,
                // The Theme Designer is not part of this build.
                designer_closed: true,
            };
            staged.apply(profile, rev, pre).map_err(|e| text(&e))?;
            Ok(Imported::Preferences)
        }
    }
}

/// Collects and writes the diagnostics file on its own thread: reading the secrets to scrub can
/// make the system ask the operator, and the journal must not wait for that.
pub fn export_diagnostics(
    path: PathBuf,
    logs: PathBuf,
    store: KeyStore,
    sections: Vec<(String, Value)>,
    emit: Emit,
) {
    let report = emit.clone();
    let spawned = std::thread::Builder::new().name("diagnostics".into()).spawn(move || {
        let r = write_diagnostics(&path, &logs, &store, sections);
        emit(DataEvent::Message(match r {
            Ok(()) => "Diagnostics saved".into(),
            Err(e) => format!("Diagnostics were not saved: {e}"),
        }));
    });
    if let Err(e) = spawned {
        report(DataEvent::Message(format!("Diagnostics were not saved: {e}")));
    }
}

fn write_diagnostics(
    path: &Path,
    logs: &Path,
    store: &KeyStore,
    sections: Vec<(String, Value)>,
) -> std::io::Result<()> {
    let mut secrets: Vec<String> = std::env::var("DEEPGRAM_API_KEY").into_iter().collect();
    secrets.extend(store.session().map(|k| k.expose(|k| k.trim().to_owned())));
    for account in [keys::DEEPGRAM_KEY, keys::REMOTE_TOKEN] {
        match keys::read(&store.store, account) {
            Ok(found) => secrets.extend(found),
            Err(e) => tracing::warn!(target: "rhema::persist", "could not read {account} to scrub it: {e}"),
        }
    }
    let now = SystemTime::now();
    let logs = match collect_logs(logs, Some(DEFAULT_WINDOW), now) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r?,
    };
    let input = DiagnosticsInput {
        app_version: VERSION.into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        gpu: None,
        sections,
        secrets,
    };
    write_atomic(path, build_bundle(&input, &logs, now).as_bytes())
}
