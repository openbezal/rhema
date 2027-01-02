//! One-time, consented import from the Tauri app (DATA-70–72).
//!
//! The old app kept three `tauri-plugin-store` files (flat JSON objects) in its app-data dir
//! (`com.openbezal.rhema`): `settings.json`, `bible.json`, `broadcast-themes.json`. They are only
//! ever **read**. [`plan`] is pure: it maps what it finds and lists every field as imported,
//! adjusted, needing confirmation, or skipped. [`apply`] writes the plan to a freshly created profile
//! in one transaction. The Deepgram key is handed back to the caller (for the OS credential store)
//! only when the operator ticked "Move my Deepgram key"; it never enters the profile or a summary.

use std::fmt;
use std::path::{Path, PathBuf};

use rhema_core::TranslationCode;
use serde_json::{Map, Value};

use crate::atomic::{MAX_DOCUMENT, read_document};
use crate::profile::{Profile, ProfileError, WriteAck};
use crate::sections::{
    self, BibleSection, COOLDOWN_MAX_MS, DeviceSelection, GAIN_DB_RANGE, OnboardingSection,
    Section, SettingsSection, THRESHOLD_RANGE, ThemesSection, TranslationSelection,
};

/// The old app's bundle identifier; its app-data dir is `<OS data dir>/com.openbezal.rhema`.
pub const OLD_IDENTIFIER: &str = "com.openbezal.rhema";
pub const SETTINGS_FILE: &str = "settings.json";
pub const BIBLE_FILE: &str = "bible.json";
pub const THEMES_FILE: &str = "broadcast-themes.json";

/// `<data_dir>/com.openbezal.rhema` (Tauri's `app_data_dir`).
pub fn old_app_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(OLD_IDENTIFIER)
}

/// A secret that never prints.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// One old file: parsed, unreadable, or absent.
#[derive(Clone, PartialEq)]
pub enum LegacyFile {
    Absent,
    Unreadable(String),
    Parsed(Map<String, Value>),
}

/// The old settings hold API keys in plain text, so `Debug` shows field names only (REL-54).
impl fmt::Debug for LegacyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LegacyFile::Absent => f.write_str("Absent"),
            LegacyFile::Unreadable(why) => f.debug_tuple("Unreadable").field(why).finish(),
            LegacyFile::Parsed(m) => {
                write!(f, "Parsed(fields: ")?;
                f.debug_list().entries(m.keys()).finish()?;
                f.write_str(")")
            }
        }
    }
}

impl LegacyFile {
    fn read(path: &Path) -> Self {
        if !path.exists() {
            return LegacyFile::Absent;
        }
        match read_document(path, MAX_DOCUMENT) {
            Err(e) => LegacyFile::Unreadable(e.to_string()),
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(m)) => LegacyFile::Parsed(m),
                Ok(_) => LegacyFile::Unreadable("not a JSON object".into()),
                Err(e) => LegacyFile::Unreadable(e.to_string()),
            },
        }
    }

    fn map(&self) -> Option<&Map<String, Value>> {
        match self {
            LegacyFile::Parsed(m) => Some(m),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LegacyFiles {
    pub dir: PathBuf,
    pub settings: LegacyFile,
    pub bible: LegacyFile,
    pub themes: LegacyFile,
}

/// Looks for the old files (read-only). `None` when none of the three exists: no offer is shown.
pub fn find(old_dir: &Path) -> Option<LegacyFiles> {
    let f = LegacyFiles {
        dir: old_dir.to_path_buf(),
        settings: LegacyFile::read(&old_dir.join(SETTINGS_FILE)),
        bible: LegacyFile::read(&old_dir.join(BIBLE_FILE)),
        themes: LegacyFile::read(&old_dir.join(THEMES_FILE)),
    };
    let any = [&f.settings, &f.bible, &f.themes]
        .iter()
        .any(|x| !matches!(x, LegacyFile::Absent));
    any.then_some(f)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemStatus {
    Imported,
    /// Imported with a change (converted, clamped, or replaced by a default).
    Adjusted,
    /// Imported but the operator must confirm it.
    Confirm,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummaryItem {
    pub field: String,
    pub status: ItemStatus,
    pub note: String,
}

/// What the import would write, plus the summary screen.
#[derive(Clone, Debug, PartialEq)]
pub struct LegacyPlan {
    pub settings: SettingsSection,
    pub bible: Option<BibleSection>,
    pub themes: Vec<Map<String, Value>>,
    /// By name.
    pub active_theme: Option<String>,
    pub onboarding: Option<bool>,
    pub deepgram_key: Option<Secret>,
    pub summary: Vec<SummaryItem>,
}

/// The 04-outputs theme importer: old `BroadcastTheme` JSON → new theme document and what was left
/// out, or why not.
pub type ThemeConverter<'a> = dyn Fn(&Map<String, Value>) -> Result<(Map<String, Value>, Option<String>), String> + 'a;

/// Facts from this machine that the mapping needs.
pub struct LegacyContext<'a> {
    /// Current input device names (for the exact-unique-name match).
    pub input_devices: &'a [String],
    pub installed: &'a [TranslationCode],
    /// The other translations are still on their way: keep the old choice for when they are here.
    pub more_coming: bool,
    pub convert_theme: &'a ThemeConverter<'a>,
    /// The name here of a theme that came with the old app, by its old id.
    pub builtin_theme: fn(&str) -> Option<&'static str>,
}

struct Plan {
    items: Vec<SummaryItem>,
}

impl Plan {
    fn add(&mut self, field: &str, status: ItemStatus, note: impl Into<String>) {
        self.items.push(SummaryItem {
            field: field.into(),
            status,
            note: note.into(),
        });
    }
}

/// `20·log10(g)` dB clamped to −20…+20; g = 0 → −20. `None` for non-finite or negative g.
pub fn gain_to_db(g: f64) -> Option<f32> {
    if !g.is_finite() || g < 0.0 {
        return None;
    }
    let (lo, hi) = GAIN_DB_RANGE;
    if g == 0.0 {
        return Some(lo);
    }
    Some(((20.0 * g.log10()) as f32).clamp(lo, hi))
}

/// Builds the plan. Pure: reads nothing but its arguments.
pub fn plan(files: &LegacyFiles, ctx: &LegacyContext<'_>) -> LegacyPlan {
    let mut p = Plan { items: Vec::new() };
    let mut settings = SettingsSection::default();
    let mut onboarding = None;
    let mut deepgram_key = None;

    for (name, f) in [
        (SETTINGS_FILE, &files.settings),
        (BIBLE_FILE, &files.bible),
        (THEMES_FILE, &files.themes),
    ] {
        if let LegacyFile::Unreadable(why) = f {
            p.add(
                name,
                ItemStatus::Skipped,
                format!("could not read the old file: {why}"),
            );
        }
    }

    if let Some(s) = files.settings.map() {
        match s.get("gain") {
            None | Some(Value::Null) => {}
            Some(v) => match v.as_f64().and_then(gain_to_db) {
                Some(db) => {
                    settings.gain_db = db;
                    p.add(
                        "gain",
                        ItemStatus::Adjusted,
                        format!("converted to {db:.1} dB"),
                    );
                }
                None => p.add("gain", ItemStatus::Adjusted, "invalid; using 0 dB"),
            },
        }
        match s.get("autoMode") {
            None | Some(Value::Null) => {}
            Some(Value::Bool(b)) => {
                settings.auto_live = *b;
                p.add(
                    "autoMode",
                    ItemStatus::Imported,
                    if *b { "Auto on" } else { "Auto off" },
                );
            }
            Some(_) => p.add("autoMode", ItemStatus::Adjusted, "invalid; Auto off"),
        }
        match s.get("confidenceThreshold") {
            None | Some(Value::Null) => {}
            Some(v) => match v
                .as_f64()
                .map(|x| x as f32)
                .filter(|x| x.is_finite() && *x >= THRESHOLD_RANGE.0 && *x <= THRESHOLD_RANGE.1)
            {
                Some(t) => {
                    settings.confidence_threshold = t;
                    p.add(
                        "confidenceThreshold",
                        ItemStatus::Imported,
                        format!("{t:.2}"),
                    );
                }
                None => p.add(
                    "confidenceThreshold",
                    ItemStatus::Adjusted,
                    format!("invalid; using {:.2}", settings.confidence_threshold),
                ),
            },
        }
        match s.get("cooldownMs") {
            None | Some(Value::Null) => {}
            Some(v) => match v
                .as_u64()
                .and_then(|x| u32::try_from(x).ok())
                .filter(|x| *x <= COOLDOWN_MAX_MS)
            {
                Some(c) => {
                    settings.cooldown_ms = c;
                    p.add("cooldownMs", ItemStatus::Imported, format!("{c} ms"));
                }
                None => p.add(
                    "cooldownMs",
                    ItemStatus::Adjusted,
                    format!("invalid; using {} ms", settings.cooldown_ms),
                ),
            },
        }
        if let Some(Value::String(name)) = s.get("audioDeviceId") {
            let matches = ctx.input_devices.iter().filter(|d| *d == name).count();
            if matches == 1 {
                settings.device = Some(DeviceSelection {
                    name: name.clone(),
                    key: None,
                    confirmed: false,
                    fallbacks: Vec::new(),
                });
                p.add(
                    "audioDeviceId",
                    ItemStatus::Confirm,
                    format!("matched \"{name}\" by name; confirm it in Settings"),
                );
            } else {
                p.add(
                    "audioDeviceId",
                    ItemStatus::Skipped,
                    format!("\"{name}\" is not connected (or not unique); choose a microphone"),
                );
            }
        }
        if let Some(Value::String(k)) = s
            .get("deepgramApiKey")
            .filter(|v| v.as_str().is_some_and(|k| !k.trim().is_empty()))
        {
            deepgram_key = Some(Secret(k.trim().to_owned()));
            p.add(
                "deepgramApiKey",
                ItemStatus::Confirm,
                "found; moved to the system keychain only if you tick \"Move my Deepgram key\"",
            );
        }
        for k in ["openaiApiKey", "claudeApiKey"] {
            if s.get(k)
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty())
            {
                p.add(k, ItemStatus::Skipped, "not used in this version");
            }
        }
        match s.get("onboardingComplete") {
            Some(Value::Bool(b)) => {
                onboarding = Some(*b);
                p.add(
                    "onboardingComplete",
                    ItemStatus::Imported,
                    if *b { "tour done" } else { "tour not done" },
                );
            }
            None | Some(Value::Null) => {}
            Some(_) => p.add("onboardingComplete", ItemStatus::Skipped, "invalid"),
        }
        match s.get("sttProvider").and_then(Value::as_str) {
            Some("whisper") => p.add(
                "sttProvider",
                ItemStatus::Adjusted,
                "Deepgram: local Whisper is not in this version",
            ),
            Some("deepgram") => p.add("sttProvider", ItemStatus::Imported, "Deepgram"),
            Some(other) => p.add(
                "sttProvider",
                ItemStatus::Adjusted,
                format!("\"{other}\" unknown; using Deepgram"),
            ),
            None => {}
        }
    }

    // Translation: the numeric id is never trusted; a code (if ever present) maps by code.
    let mut bible = None;
    if let Some(b) = files.bible.map() {
        let code = b
            .get("translationSelection")
            .and_then(|s| s.get("code").or_else(|| s.get("primary")))
            .and_then(Value::as_str)
            .and_then(|c| TranslationCode::new(c).ok());
        match code {
            Some(c) if ctx.more_coming || ctx.installed.contains(&c) => {
                bible = Some(BibleSection {
                    translation_selection: Some(TranslationSelection {
                        version: 1,
                        primary: c.to_string(),
                        secondary: None,
                    }),
                    ..Default::default()
                });
                let here = ctx.installed.contains(&c);
                let note = if here { c.to_string() } else { format!("{c}, as soon as it is on this computer") };
                p.add("translation", ItemStatus::Imported, note);
            }
            Some(c) => {
                bible = Some(BibleSection::default());
                p.add(
                    "translation",
                    ItemStatus::Skipped,
                    format!("{c} is not installed; choose a translation"),
                );
            }
            None => {
                // A Bible section with no selection makes startup show the chooser, unpreselected.
                bible = Some(BibleSection::default());
                if b.contains_key("activeTranslationId") {
                    p.add(
                        "activeTranslationId",
                        ItemStatus::Skipped,
                        "old numeric ids are not reliable; choose your translation",
                    );
                }
            }
        }
    }

    let (mut themes, mut active_theme) = (Vec::new(), None);
    if let Some(t) = files.themes.map() {
        if let Some(Value::Array(list)) = t.get("customThemes") {
            for th in list {
                let Value::Object(th) = th else {
                    p.add("theme", ItemStatus::Skipped, "not a theme");
                    continue;
                };
                let name = th
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Untitled")
                    .to_owned();
                if th.get("builtin").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                match (ctx.convert_theme)(th) {
                    Ok((conv, left_out)) => {
                        themes.push(conv);
                        let status = if left_out.is_some() { ItemStatus::Adjusted } else { ItemStatus::Imported };
                        p.add(&format!("theme \"{name}\""), status, left_out.unwrap_or_else(|| "converted".into()));
                    }
                    Err(why) => p.add(
                        &format!("theme \"{name}\""),
                        ItemStatus::Skipped,
                        format!("could not convert: {why}"),
                    ),
                }
            }
            themes.truncate(sections::MAX_THEMES);
        }
        active_theme = t.get("activeThemeId").and_then(Value::as_str).and_then(|id| {
            let text = |t: &Map<String, Value>, k: &str| t.get(k).and_then(Value::as_str).map(str::to_owned);
            let own = themes.iter().find(|t| text(t, "id").as_deref() == Some(id));
            own.map_or_else(|| (ctx.builtin_theme)(id).map(str::to_owned), |t| text(t, "name"))
        });
        if t.get("outputs").is_some() {
            p.add(
                "outputs",
                ItemStatus::Skipped,
                "set up displays and NDI again in Outputs",
            );
        }
    }

    LegacyPlan {
        settings,
        bible,
        themes,
        active_theme,
        onboarding,
        deepgram_key,
        summary: p.items,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LegacyError {
    #[error("the import only runs on a new profile")]
    NotFresh,
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Section(#[from] sections::SectionError),
}

/// The result of [`apply`].
#[derive(Debug)]
pub struct Applied {
    pub ack: WriteAck,
    /// Put this in the OS credential store; present only with consent.
    pub key_to_store: Option<Secret>,
    pub summary: Vec<SummaryItem>,
}

/// Writes the plan to a fresh profile (revision 0) in one transaction.
pub fn apply(
    plan: LegacyPlan,
    profile: &mut Profile,
    move_deepgram_key: bool,
) -> Result<Applied, LegacyError> {
    if profile.revision()? != 0 {
        return Err(LegacyError::NotFresh);
    }
    let mut summary = plan.summary;
    let key_to_store = if move_deepgram_key {
        plan.deepgram_key
    } else {
        None
    };
    for item in summary.iter_mut().filter(|i| i.field == "deepgramApiKey") {
        if key_to_store.is_some() {
            item.status = ItemStatus::Imported;
            item.note = "moved to the system keychain; the old app still has its copy — delete the old app's data if you want it gone".into();
        } else {
            item.status = ItemStatus::Skipped;
            item.note = "not moved; enter it in Settings".into();
        }
    }
    let mut changes = vec![(
        Section::Settings,
        sections::encode(Section::Settings, &plan.settings)?,
    )];
    if let Some(b) = &plan.bible {
        changes.push((Section::Bible, sections::encode(Section::Bible, b)?));
    }
    if !plan.themes.is_empty() || plan.active_theme.is_some() {
        changes.push((
            Section::Themes,
            sections::encode(
                Section::Themes,
                &ThemesSection {
                    custom: plan.themes,
                    active_theme_id: plan.active_theme,
                    ..Default::default()
                },
            )?,
        ));
    }
    if let Some(done) = plan.onboarding {
        changes.push((
            Section::Onboarding,
            sections::encode(
                Section::Onboarding,
                &OnboardingSection {
                    complete: done,
                    extra: Map::new(),
                },
            )?,
        ));
    }
    let ack = profile.write(0, changes)?;
    Ok(Applied {
        ack,
        key_to_store,
        summary,
    })
}
