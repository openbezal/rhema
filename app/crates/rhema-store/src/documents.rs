//! Portable documents: `rhema.session`, `rhema.preferences`, `rhema.themes` (DATA-60–65, §4.7).
//!
//! Exports are built from typed structs that have no field for API keys, proxy credentials, device
//! keys or names, monitor/output/NDI ids, onboarding state, partial transcript, runtime Live state or
//! row ids, so none can leak (DATA-61). Import parses the whole document, checks kind and version,
//! strips unknown fields at every level (serde ignores them) and checks bounds before returning
//! anything (DATA-62).

use std::path::Path;

use rhema_core::{PassageRef, TranslationCode, VerseRef};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::atomic::{DocError, MAX_DOCUMENT, read_document};
use crate::profile::Snapshot;
use crate::sections::{
    BibleSection, BookOverride, MAX_THEMES, Section, SectionError, SettingsSection, ThemesSection,
    normalize_overrides,
};

pub const KIND_SESSION: &str = "rhema.session";
pub const KIND_PREFERENCES: &str = "rhema.preferences";
pub const KIND_THEMES: &str = "rhema.themes";
pub const VERSION: u32 = 1;

pub const MAX_TRANSCRIPT: usize = 100_000;
pub const MAX_QUEUE: usize = 10_000;
pub const MAX_DETECTIONS: usize = 1_000;
pub const MAX_SUGGESTIONS: usize = 1_000;
pub const MAX_LIVE_LOG: usize = 20_000;
pub const MAX_TEXT_CHARS: usize = 200_000;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Read(#[from] DocError),
    #[error("not a Rhema document: {0}")]
    Malformed(String),
    #[error("expected a {expected} document, found {found}")]
    WrongKind {
        expected: &'static str,
        found: String,
    },
    #[error("Made by a newer Rhema (document version {0})")]
    NewerVersion(u64),
    #[error("{0}")]
    Bounds(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub seq: u64,
    #[serde(default)]
    pub audio_start_ms: Option<i64>,
    pub text: String,
    #[serde(default)]
    pub confidence: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueSource {
    Manual,
    Direct,
    Suggestion,
    Upcoming,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueueEntry {
    #[serde(rename = "ref")]
    pub reference: VerseRef,
    #[serde(default)]
    pub end: Option<u16>,
    pub book_label: String,
    pub text: String,
    pub source: QueueSource,
    pub added_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreKind {
    Reference,
    FtsRank,
    Cosine,
    Hybrid,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetectionEntry {
    #[serde(rename = "ref")]
    pub reference: VerseRef,
    pub text: String,
    pub score_kind: ScoreKind,
    #[serde(default)]
    pub score: Option<f64>,
    pub detected_at: String,
    #[serde(default)]
    pub transcript_seq: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SuggestionEntry {
    #[serde(rename = "ref")]
    pub reference: VerseRef,
    pub text: String,
    pub score_kind: ScoreKind,
    #[serde(default)]
    pub score: Option<f64>,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveAction {
    Present,
    Clear,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveLogEntry {
    pub at: String,
    pub action: LiveAction,
    #[serde(rename = "ref", default)]
    pub reference: Option<VerseRef>,
    #[serde(default)]
    pub end: Option<u16>,
    /// The title of the song shown, once per song.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<String>,
    #[serde(default)]
    pub clear_mode: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionDocument {
    pub kind: String,
    pub version: u32,
    pub app_version: String,
    pub created_at: String,
    pub session: SessionMeta,
    #[serde(default)]
    pub transcript: Vec<TranscriptEntry>,
    #[serde(default)]
    pub queue: Vec<QueueEntry>,
    #[serde(default)]
    pub detections: Vec<DetectionEntry>,
    #[serde(default)]
    pub suggestions: Vec<SuggestionEntry>,
    #[serde(default)]
    pub live_log: Vec<LiveLogEntry>,
    #[serde(default = "current_snapshot")]
    pub detection_scope: String,
}

fn current_snapshot() -> String {
    "current-snapshot".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranslationPrefs {
    pub primary: TranslationCode,
    #[serde(default)]
    pub secondary: Option<TranslationCode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetectionPrefs {
    pub auto_live: bool,
    pub follow_detections: bool,
    pub confidence_threshold: f32,
    pub cooldown_ms: u32,
    pub suggestion_capacity: u32,
    pub suggestion_retention_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioPrefs {
    pub gain_db: f32,
    pub channel_mode: String,
    pub auto_switch: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptionPrefs {
    pub provider: String,
    pub language: String,
    #[serde(default)]
    pub custom_keyterms: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    pub translation: TranslationPrefs,
    #[serde(default)]
    pub book_display_overrides: Vec<BookOverride>,
    pub detection: DetectionPrefs,
    pub audio: AudioPrefs,
    pub transcription: TranscriptionPrefs,
    #[serde(default)]
    pub custom_themes: Vec<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreferencesDocument {
    pub kind: String,
    pub version: u32,
    pub app_version: String,
    pub created_at: String,
    pub preferences: Preferences,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemesDocument {
    pub kind: String,
    pub version: u32,
    pub app_version: String,
    pub created_at: String,
    pub themes: Vec<Map<String, Value>>,
}

/// Any imported document.
#[derive(Clone, Debug, PartialEq)]
pub enum Document {
    Session(Box<SessionDocument>),
    Preferences(Box<PreferencesDocument>),
    Themes(ThemesDocument),
}

fn bounds(what: &str, n: usize, max: usize) -> Result<(), ImportError> {
    if n > max {
        Err(ImportError::Bounds(format!(
            "{what}: {n} entries, at most {max}"
        )))
    } else {
        Ok(())
    }
}

fn text_ok(what: &str, s: &str) -> Result<(), ImportError> {
    if s.chars().count() > MAX_TEXT_CHARS {
        Err(ImportError::Bounds(format!(
            "{what}: text longer than {MAX_TEXT_CHARS} characters"
        )))
    } else {
        Ok(())
    }
}

fn finite(what: &str, v: Option<f64>) -> Result<(), ImportError> {
    match v {
        Some(x) if !x.is_finite() => {
            Err(ImportError::Bounds(format!("{what}: number is not finite")))
        }
        _ => Ok(()),
    }
}

fn verse_ok(what: &str, r: &VerseRef, end: Option<u16>) -> Result<(), ImportError> {
    let p = r.passage;
    if PassageRef::new(p.book, p.chapter, p.verse).is_none() || end.is_some_and(|e| e < p.verse) {
        return Err(ImportError::Bounds(format!(
            "{what}: {} {}:{} is not a canonical reference",
            p.book, p.chapter, p.verse
        )));
    }
    Ok(())
}

impl SessionDocument {
    /// Bounds, canonical refs and finite numbers (DATA-62); exports run it too.
    pub fn validate(&self) -> Result<(), ImportError> {
        bounds("transcript", self.transcript.len(), MAX_TRANSCRIPT)?;
        bounds("queue", self.queue.len(), MAX_QUEUE)?;
        bounds("detections", self.detections.len(), MAX_DETECTIONS)?;
        bounds("suggestions", self.suggestions.len(), MAX_SUGGESTIONS)?;
        bounds("live_log", self.live_log.len(), MAX_LIVE_LOG)?;
        for t in &self.transcript {
            text_ok("transcript", &t.text)?;
            finite("transcript confidence", t.confidence)?;
        }
        for q in &self.queue {
            text_ok("queue", &q.text)?;
            verse_ok("queue", &q.reference, q.end)?;
        }
        for d in &self.detections {
            text_ok("detections", &d.text)?;
            verse_ok("detections", &d.reference, None)?;
            finite("detection score", d.score)?;
        }
        for s in &self.suggestions {
            text_ok("suggestions", &s.text)?;
            verse_ok("suggestions", &s.reference, None)?;
            finite("suggestion score", s.score)?;
        }
        for l in &self.live_log {
            if let Some(r) = &l.reference {
                verse_ok("live_log", r, l.end)?;
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ImportError> {
        self.validate()?;
        to_bytes(self)
    }
}

impl Preferences {
    pub fn validate(&self) -> Result<(), ImportError> {
        if self.translation.secondary.as_ref() == Some(&self.translation.primary) {
            return Err(ImportError::Bounds(
                "primary and secondary translations must differ".into(),
            ));
        }
        normalize_overrides(&self.book_display_overrides).map_err(ImportError::Bounds)?;
        bounds("custom_themes", self.custom_themes.len(), MAX_THEMES)?;
        let mut s = SettingsSection::default();
        apply_portable(&mut s, self);
        s.validate().map_err(|e| ImportError::Bounds(e.reason))?;
        Ok(())
    }
}

/// Copies the portable settings in `p` onto a settings section, leaving machine-local fields.
pub(crate) fn apply_portable(s: &mut SettingsSection, p: &Preferences) {
    s.auto_live = p.detection.auto_live;
    s.follow_detections = p.detection.follow_detections;
    s.confidence_threshold = p.detection.confidence_threshold;
    s.cooldown_ms = p.detection.cooldown_ms;
    s.suggestion_capacity = p.detection.suggestion_capacity;
    s.suggestion_retention_ms = p.detection.suggestion_retention_ms;
    s.gain_db = p.audio.gain_db;
    s.channel_mode = p.audio.channel_mode.clone();
    s.auto_switch = p.audio.auto_switch;
    s.stt_provider = p.transcription.provider.clone();
    s.language = p.transcription.language.clone();
    s.custom_keyterms = p.transcription.custom_keyterms.clone();
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error(transparent)]
    Section(#[from] SectionError),
    #[error("no primary translation is chosen yet")]
    NoTranslation,
    #[error(transparent)]
    Invalid(#[from] ImportError),
}

impl PreferencesDocument {
    /// Builds the portable subset of the profile. Machine-local and secret fields have no slot in
    /// the document type, so they cannot be exported.
    pub fn from_profile(
        snap: &Snapshot,
        app_version: &str,
        created_at: &str,
    ) -> Result<Self, ExportError> {
        let s: SettingsSection = snap.typed(Section::Settings)?;
        let b: BibleSection = snap.typed(Section::Bible)?;
        let t: ThemesSection = snap.typed(Section::Themes)?;
        let sel = b
            .translation_selection
            .as_ref()
            .ok_or(ExportError::NoTranslation)?;
        let primary = TranslationCode::new(&sel.primary).map_err(|_| ExportError::NoTranslation)?;
        let secondary = sel
            .secondary
            .as_deref()
            .and_then(|c| TranslationCode::new(c).ok());
        let doc = PreferencesDocument {
            kind: KIND_PREFERENCES.into(),
            version: VERSION,
            app_version: app_version.into(),
            created_at: created_at.into(),
            preferences: Preferences {
                translation: TranslationPrefs { primary, secondary },
                book_display_overrides: b.book_display_overrides,
                detection: DetectionPrefs {
                    auto_live: s.auto_live,
                    follow_detections: s.follow_detections,
                    confidence_threshold: s.confidence_threshold,
                    cooldown_ms: s.cooldown_ms,
                    suggestion_capacity: s.suggestion_capacity,
                    suggestion_retention_ms: s.suggestion_retention_ms,
                },
                audio: AudioPrefs {
                    gain_db: s.gain_db,
                    channel_mode: s.channel_mode,
                    auto_switch: s.auto_switch,
                },
                transcription: TranscriptionPrefs {
                    provider: s.stt_provider,
                    language: s.language,
                    custom_keyterms: s.custom_keyterms,
                },
                custom_themes: t.custom,
            },
        };
        doc.preferences.validate()?;
        Ok(doc)
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ImportError> {
        self.preferences.validate()?;
        to_bytes(self)
    }
}

impl ThemesDocument {
    pub fn from_profile(
        snap: &Snapshot,
        app_version: &str,
        created_at: &str,
    ) -> Result<Self, ExportError> {
        let t: ThemesSection = snap.typed(Section::Themes)?;
        Ok(ThemesDocument {
            kind: KIND_THEMES.into(),
            version: VERSION,
            app_version: app_version.into(),
            created_at: created_at.into(),
            themes: t.custom,
        })
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ImportError> {
        bounds("themes", self.themes.len(), MAX_THEMES)?;
        to_bytes(self)
    }
}

fn to_bytes<T: Serialize>(v: &T) -> Result<Vec<u8>, ImportError> {
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| ImportError::Malformed(e.to_string()))?;
    if bytes.len() > MAX_DOCUMENT {
        return Err(ImportError::Bounds(format!(
            "document larger than {MAX_DOCUMENT} bytes"
        )));
    }
    Ok(bytes)
}

/// Parses and fully validates a document before anything is shown (DATA-62).
pub fn parse_document(text: &str) -> Result<Document, ImportError> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| ImportError::Malformed(e.to_string()))?;
    let Value::Object(map) = &value else {
        return Err(ImportError::Malformed("not a JSON object".into()));
    };
    let kind = map
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| ImportError::Malformed("missing kind".into()))?;
    let version = map
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| ImportError::Malformed("missing version".into()))?;
    if version > u64::from(VERSION) {
        return Err(ImportError::NewerVersion(version));
    }
    if version != u64::from(VERSION) {
        return Err(ImportError::Malformed(format!(
            "unsupported version {version}"
        )));
    }
    let typed = |e: serde_json::Error| ImportError::Malformed(e.to_string());
    match kind {
        KIND_SESSION => {
            let d: SessionDocument = serde_json::from_value(value).map_err(typed)?;
            d.validate()?;
            Ok(Document::Session(Box::new(d)))
        }
        KIND_PREFERENCES => {
            let d: PreferencesDocument = serde_json::from_value(value).map_err(typed)?;
            d.preferences.validate()?;
            Ok(Document::Preferences(Box::new(d)))
        }
        KIND_THEMES => {
            let d: ThemesDocument = serde_json::from_value(value).map_err(typed)?;
            bounds("themes", d.themes.len(), MAX_THEMES)?;
            Ok(Document::Themes(d))
        }
        other => Err(ImportError::Malformed(format!("unknown kind {other}"))),
    }
}

/// Reads (≤ 64 MiB, strict UTF-8) and parses a document file.
pub fn read_document_file(path: &Path) -> Result<Document, ImportError> {
    parse_document(&read_document(path, MAX_DOCUMENT)?)
}

/// Opens a `rhema.session` for the read-only reference view (DATA-63). It returns a value and
/// touches no state, so a failed open leaves the previous reference as it was.
pub fn open_session_reference(path: &Path) -> Result<SessionDocument, ImportError> {
    match read_document_file(path)? {
        Document::Session(s) => Ok(*s),
        Document::Preferences(_) => Err(ImportError::WrongKind {
            expected: KIND_SESSION,
            found: KIND_PREFERENCES.into(),
        }),
        Document::Themes(_) => Err(ImportError::WrongKind {
            expected: KIND_SESSION,
            found: KIND_THEMES.into(),
        }),
    }
}
