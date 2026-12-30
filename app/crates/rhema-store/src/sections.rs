//! Typed profile sections (06-data §4.6, §4.10).
//!
//! Each section is stored as a JSON object. The typed structs validate what Rhema reads and keep
//! every field they do not know in `extra`, so a write never drops data written by a newer build.

use std::fmt;

use rhema_core::TranslationCode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

/// The sections of `profile.sqlite3`, matching the table's CHECK constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Settings,
    Bible,
    Outputs,
    Themes,
    Keyboard,
    Network,
    Onboarding,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::Settings,
        Section::Bible,
        Section::Outputs,
        Section::Themes,
        Section::Keyboard,
        Section::Network,
        Section::Onboarding,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Section::Settings => "settings",
            Section::Bible => "bible",
            Section::Outputs => "outputs",
            Section::Themes => "themes",
            Section::Keyboard => "keyboard",
            Section::Network => "network",
            Section::Onboarding => "onboarding",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }

    /// Current schema number of each section's JSON.
    pub fn schema(self) -> i64 {
        1
    }
}

impl fmt::Display for Section {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{section}: {reason}")]
pub struct SectionError {
    pub section: Section,
    pub reason: String,
}

fn err(section: Section, reason: impl Into<String>) -> SectionError {
    SectionError {
        section,
        reason: reason.into(),
    }
}

/// Parses a stored object into a typed section.
pub fn decode<T: serde::de::DeserializeOwned>(
    section: Section,
    map: &Map<String, Value>,
) -> Result<T, SectionError> {
    serde_json::from_value(Value::Object(map.clone())).map_err(|e| err(section, e.to_string()))
}

/// Serialises a typed section to the object stored in the profile.
pub fn encode<T: Serialize>(
    section: Section,
    value: &T,
) -> Result<Map<String, Value>, SectionError> {
    match serde_json::to_value(value).map_err(|e| err(section, e.to_string()))? {
        Value::Object(m) => Ok(m),
        _ => Err(err(section, "not an object")),
    }
}

/// Machine-local audio input choice. Never exported (06-data §4.10).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceSelection {
    pub name: String,
    /// Stable device key once known; the old app stored only a name.
    #[serde(default)]
    pub key: Option<String>,
    /// False until the operator confirms a name-matched device (DATA-71).
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub fallbacks: Vec<String>,
}

fn d_threshold() -> f32 {
    0.8
}
fn d_cooldown() -> u32 {
    2500
}
fn d_capacity() -> u32 {
    25
}
fn d_retention() -> u32 {
    60_000
}
fn d_auto() -> String {
    "auto".into()
}
fn d_true() -> bool {
    true
}
fn d_provider() -> String {
    "deepgram".into()
}
fn d_language() -> String {
    "en".into()
}

/// `settings` section. Portable fields plus machine-local `device`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsSection {
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub auto_live: bool,
    #[serde(default)]
    pub follow_detections: bool,
    #[serde(default = "d_threshold")]
    pub confidence_threshold: f32,
    #[serde(default = "d_cooldown")]
    pub cooldown_ms: u32,
    #[serde(default = "d_capacity")]
    pub suggestion_capacity: u32,
    #[serde(default = "d_retention")]
    pub suggestion_retention_ms: u32,
    #[serde(default = "d_auto")]
    pub channel_mode: String,
    #[serde(default = "d_true")]
    pub auto_switch: bool,
    #[serde(default = "d_provider")]
    pub stt_provider: String,
    #[serde(default = "d_language")]
    pub language: String,
    #[serde(default)]
    pub custom_keyterms: Vec<String>,
    #[serde(default)]
    pub device: Option<DeviceSelection>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for SettingsSection {
    fn default() -> Self {
        serde_json::from_value(Value::Object(Map::new())).unwrap_or_else(|_| unreachable_default())
    }
}

// Only reachable if the defaults above stop deserialising from `{}`, which a test pins.
fn unreachable_default() -> SettingsSection {
    SettingsSection {
        gain_db: 0.0,
        auto_live: false,
        follow_detections: false,
        confidence_threshold: d_threshold(),
        cooldown_ms: d_cooldown(),
        suggestion_capacity: d_capacity(),
        suggestion_retention_ms: d_retention(),
        channel_mode: d_auto(),
        auto_switch: true,
        stt_provider: d_provider(),
        language: d_language(),
        custom_keyterms: Vec::new(),
        device: None,
        extra: Map::new(),
    }
}

pub const GAIN_DB_RANGE: (f32, f32) = (-20.0, 20.0);
pub const THRESHOLD_RANGE: (f32, f32) = (0.5, 1.0);
pub const COOLDOWN_MAX_MS: u32 = 60_000;

impl SettingsSection {
    pub fn validate(&self) -> Result<(), SectionError> {
        let s = Section::Settings;
        let in_range = |v: f32, (lo, hi): (f32, f32)| v.is_finite() && v >= lo && v <= hi;
        if !in_range(self.gain_db, GAIN_DB_RANGE) {
            return Err(err(s, "gain_db out of range"));
        }
        if !in_range(self.confidence_threshold, THRESHOLD_RANGE) {
            return Err(err(s, "confidence_threshold out of range"));
        }
        if self.cooldown_ms > COOLDOWN_MAX_MS {
            return Err(err(s, "cooldown_ms out of range"));
        }
        if !matches!(
            self.channel_mode.as_str(),
            "auto" | "left" | "right" | "mix"
        ) {
            return Err(err(s, "unknown channel_mode"));
        }
        if self.custom_keyterms.len() > 100
            || self.custom_keyterms.iter().any(|k| k.chars().count() > 100)
        {
            return Err(err(s, "too many or too long keyterms"));
        }
        Ok(())
    }
}

/// DATA-32. Codes are kept as written so an unreadable selection can be reported, not guessed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationSelection {
    pub version: u32,
    pub primary: String,
    #[serde(default)]
    pub secondary: Option<String>,
}

/// DATA-35.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookOverride {
    pub translation_code: TranslationCode,
    pub book_number: u8,
    pub label: String,
}

pub const MAX_BOOK_OVERRIDES: usize = 6_600;

impl BookOverride {
    /// NFC, trimmed, 1–120 chars, no C0/C1 controls, book 1–66.
    pub fn normalized(&self) -> Result<Self, String> {
        let label: String = self.label.nfc().collect::<String>().trim().to_owned();
        let n = label.chars().count();
        if !(1..=120).contains(&n) || label.chars().any(char::is_control) {
            return Err(format!(
                "bad label for {} book {}",
                self.translation_code, self.book_number
            ));
        }
        if !(1..=66).contains(&self.book_number) {
            return Err(format!("book {} does not exist", self.book_number));
        }
        Ok(Self {
            translation_code: self.translation_code.clone(),
            book_number: self.book_number,
            label,
        })
    }
}

/// Checks DATA-35's limits and normalises every label.
pub fn normalize_overrides(list: &[BookOverride]) -> Result<Vec<BookOverride>, String> {
    if list.len() > MAX_BOOK_OVERRIDES {
        return Err("too many book display names".into());
    }
    let mut seen = std::collections::HashSet::new();
    list.iter()
        .map(|o| {
            if !seen.insert((o.translation_code.clone(), o.book_number)) {
                return Err(format!(
                    "duplicate display name for {} book {}",
                    o.translation_code, o.book_number
                ));
            }
            o.normalized()
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BibleSection {
    #[serde(default)]
    pub translation_selection: Option<TranslationSelection>,
    #[serde(default)]
    pub book_display_overrides: Vec<BookOverride>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// DATA-33/34 startup resolution of the saved translation selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionResolution {
    Ready {
        primary: TranslationCode,
        secondary: Option<TranslationCode>,
        /// A saved secondary that is no longer installed (shown once, then treated as None).
        missing_secondary: Option<String>,
    },
    /// Show the blocking chooser with no preselection.
    NeedsChoice { reason: String },
    /// No translations installed at all.
    Unavailable,
}

impl BibleSection {
    /// `None` section (fresh install) → KJV if installed. Never guesses from position, id or language.
    pub fn resolve(
        section: Option<&BibleSection>,
        installed: &[TranslationCode],
    ) -> SelectionResolution {
        if installed.is_empty() {
            return SelectionResolution::Unavailable;
        }
        let is_installed = |c: &str| {
            TranslationCode::new(c)
                .ok()
                .filter(|c| installed.iter().filter(|i| *i == c).count() == 1)
        };
        let Some(sel) = section.and_then(|s| s.translation_selection.as_ref()) else {
            return match is_installed("KJV") {
                Some(kjv) if section.is_none() => SelectionResolution::Ready {
                    primary: kjv,
                    secondary: None,
                    missing_secondary: None,
                },
                Some(_) => SelectionResolution::NeedsChoice {
                    reason: "no saved translation".into(),
                },
                None => SelectionResolution::NeedsChoice {
                    reason: "KJV is not installed".into(),
                },
            };
        };
        if sel.version != 1 {
            return SelectionResolution::NeedsChoice {
                reason: format!("unknown selection version {}", sel.version),
            };
        }
        let Some(primary) = is_installed(&sel.primary) else {
            return SelectionResolution::NeedsChoice {
                reason: format!("{} is not installed", sel.primary),
            };
        };
        let (secondary, missing_secondary) = match sel.secondary.as_deref() {
            None => (None, None),
            Some(c) => match is_installed(c).filter(|s| *s != primary) {
                Some(s) => (Some(s), None),
                None => (None, Some(c.to_owned())),
            },
        };
        SelectionResolution::Ready {
            primary,
            secondary,
            missing_secondary,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemesSection {
    /// Custom themes (04-outputs theme documents). Built-ins are never stored.
    #[serde(default)]
    pub custom: Vec<Map<String, Value>>,
    #[serde(default)]
    pub active_theme_id: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

pub const MAX_THEMES: usize = 1_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingSection {
    #[serde(default)]
    pub complete: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Validates a section value before it is written.
pub fn validate(section: Section, map: &Map<String, Value>) -> Result<(), SectionError> {
    match section {
        Section::Settings => decode::<SettingsSection>(section, map)?.validate(),
        Section::Bible => {
            let b: BibleSection = decode(section, map)?;
            normalize_overrides(&b.book_display_overrides).map_err(|e| err(section, e))?;
            if let Some(s) = &b.translation_selection
                && s.secondary.as_deref() == Some(s.primary.as_str())
            {
                return Err(err(section, "primary and secondary must differ"));
            }
            Ok(())
        }
        Section::Themes => {
            let t: ThemesSection = decode(section, map)?;
            if t.custom.len() > MAX_THEMES {
                return Err(err(section, "more than 1000 themes"));
            }
            Ok(())
        }
        Section::Onboarding => decode::<OnboardingSection>(section, map).map(|_| ()),
        Section::Outputs | Section::Keyboard | Section::Network => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(list: &[&str]) -> Vec<TranslationCode> {
        list.iter()
            .map(|c| TranslationCode::new(c).unwrap())
            .collect()
    }

    #[test]
    fn defaults_come_from_empty_objects_and_unknown_fields_survive() {
        let s = SettingsSection::default();
        assert_eq!(s, unreachable_default());
        let mut m = Map::new();
        m.insert("future_field".into(), Value::from(7));
        m.insert("gain_db".into(), Value::from(3.0));
        let s: SettingsSection = decode(Section::Settings, &m).unwrap();
        assert_eq!(s.gain_db, 3.0);
        let back = encode(Section::Settings, &s).unwrap();
        assert_eq!(back.get("future_field"), Some(&Value::from(7)));
    }

    #[test]
    fn selection_resolution_data_33() {
        let inst = codes(&["KJV", "ESV", "NIV"]);
        let ready = |p: &str, s: Option<&str>| BibleSection {
            translation_selection: Some(TranslationSelection {
                version: 1,
                primary: p.into(),
                secondary: s.map(Into::into),
            }),
            ..Default::default()
        };
        assert!(
            matches!(BibleSection::resolve(None, &inst), SelectionResolution::Ready { ref primary, .. } if primary.as_str() == "KJV")
        );
        assert!(matches!(
            BibleSection::resolve(None, &codes(&["ESV"])),
            SelectionResolution::NeedsChoice { .. }
        ));
        assert_eq!(
            BibleSection::resolve(None, &[]),
            SelectionResolution::Unavailable
        );
        assert!(
            matches!(BibleSection::resolve(Some(&ready("esv", None)), &inst), SelectionResolution::Ready { ref primary, .. } if primary.as_str() == "ESV")
        );
        assert!(
            matches!(
                BibleSection::resolve(Some(&ready("AMP", None)), &inst),
                SelectionResolution::NeedsChoice { .. }
            ),
            "primary never substituted"
        );
        match BibleSection::resolve(Some(&ready("ESV", Some("BSRK"))), &inst) {
            SelectionResolution::Ready {
                secondary,
                missing_secondary,
                ..
            } => {
                assert_eq!(secondary, None);
                assert_eq!(missing_secondary.as_deref(), Some("BSRK"));
            }
            other => panic!("{other:?}"),
        }
        let mut v2 = ready("ESV", None);
        if let Some(s) = v2.translation_selection.as_mut() {
            s.version = 2;
        }
        assert!(matches!(
            BibleSection::resolve(Some(&v2), &inst),
            SelectionResolution::NeedsChoice { .. }
        ));
        // A section exists but has no selection (unreadable / never chosen): ask, do not default.
        assert!(matches!(
            BibleSection::resolve(Some(&BibleSection::default()), &inst),
            SelectionResolution::NeedsChoice { .. }
        ));
    }

    #[test]
    fn override_labels() {
        let o = |l: &str| BookOverride {
            translation_code: TranslationCode::new("KJV").unwrap(),
            book_number: 66,
            label: l.into(),
        };
        assert_eq!(
            o("  Re\u{301}ve\u{301}lation ").normalized().unwrap().label,
            "Révélation"
        );
        assert!(o("").normalized().is_err());
        assert!(o("a\u{85}b").normalized().is_err(), "C1 control");
        assert!(
            normalize_overrides(&[o("A"), o("B")]).is_err(),
            "duplicate (code, book)"
        );
    }

    #[test]
    fn settings_validation() {
        let mut s = SettingsSection::default();
        assert!(s.validate().is_ok());
        s.confidence_threshold = 0.2;
        assert!(s.validate().is_err());
        s.confidence_threshold = 0.8;
        s.gain_db = f32::NAN;
        assert!(s.validate().is_err());
    }
}
