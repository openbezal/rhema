//! Staged preference restore (DATA-64) and theme import (DATA-65).
//!
//! 1. [`stage`] maps each translation code in the document to an installed one. An unavailable
//!    primary needs an explicit [`StagedRestore::pick_primary`]; None is a valid secondary pick.
//! 2. [`StagedRestore::apply`] commits in **one** profile transaction, merged into the current
//!    sections so machine-local and unknown fields survive. Themes are appended as copies with
//!    fresh ids (total ≤ 1000).
//! 3. Dropping the [`StagedRestore`] is Cancel: nothing was written.

use rhema_core::TranslationCode;
use serde_json::{Map, Value};

use crate::documents::{PreferencesDocument, apply_portable};
use crate::profile::{Profile, ProfileError, WriteAck};
use crate::sections::{
    self, BibleSection, MAX_THEMES, Section, SettingsSection, ThemesSection, TranslationSelection,
};

#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    #[error("{0}")]
    Precondition(&'static str),
    #[error("choose a primary translation: {0} is not installed")]
    PrimaryUnmapped(String),
    #[error("{0} is not installed")]
    NotInstalled(String),
    #[error("more than {MAX_THEMES} themes")]
    TooManyThemes,
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Section(#[from] sections::SectionError),
}

/// How one code in the document maps to this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeMapping {
    /// The code in the document.
    pub from: Option<TranslationCode>,
    /// What it will be restored as (`None` = unset / needs a pick for primary).
    pub to: Option<TranslationCode>,
    /// Whether `from` is installed here.
    pub available: bool,
}

/// DATA-64 preconditions, as known to the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preconditions {
    pub transcription_stopped: bool,
    pub live_off: bool,
    pub designer_closed: bool,
}

impl Preconditions {
    fn check(self) -> Result<(), RestoreError> {
        if !self.transcription_stopped {
            return Err(RestoreError::Precondition("Stop transcription first"));
        }
        if !self.live_off {
            return Err(RestoreError::Precondition("Go off air first"));
        }
        if !self.designer_closed {
            return Err(RestoreError::Precondition("Close the Theme Designer first"));
        }
        Ok(())
    }
}

/// The review screen's model.
#[derive(Clone, Debug, PartialEq)]
pub struct StagedRestore {
    doc: PreferencesDocument,
    installed: Vec<TranslationCode>,
    pub primary: CodeMapping,
    pub secondary: CodeMapping,
}

pub fn stage(doc: PreferencesDocument, installed: &[TranslationCode]) -> StagedRestore {
    let has = |c: &TranslationCode| installed.contains(c);
    let p = doc.preferences.translation.primary.clone();
    let primary = CodeMapping {
        available: has(&p),
        to: has(&p).then(|| p.clone()),
        from: Some(p),
    };
    let secondary = match doc.preferences.translation.secondary.clone() {
        Some(s) => CodeMapping {
            available: has(&s),
            to: has(&s).then(|| s.clone()),
            from: Some(s),
        },
        None => CodeMapping {
            from: None,
            to: None,
            available: true,
        },
    };
    StagedRestore {
        doc,
        installed: installed.to_vec(),
        primary,
        secondary,
    }
}

impl StagedRestore {
    /// True while the primary has no installed target.
    pub fn needs_pick(&self) -> bool {
        self.primary.to.is_none()
    }

    pub fn document(&self) -> &PreferencesDocument {
        &self.doc
    }

    pub fn pick_primary(&mut self, code: TranslationCode) -> Result<(), RestoreError> {
        if !self.installed.contains(&code) {
            return Err(RestoreError::NotInstalled(code.to_string()));
        }
        self.primary.to = Some(code);
        Ok(())
    }

    pub fn pick_secondary(&mut self, code: Option<TranslationCode>) -> Result<(), RestoreError> {
        if let Some(c) = &code
            && !self.installed.contains(c)
        {
            return Err(RestoreError::NotInstalled(c.to_string()));
        }
        self.secondary.to = code;
        Ok(())
    }

    /// [Apply]: one transaction at `expected_revision`. Preserves transcript, queue, Live,
    /// credentials, mic, output assignments and the active theme (none of which it touches).
    pub fn apply(
        self,
        profile: &mut Profile,
        expected_revision: u64,
        pre: Preconditions,
    ) -> Result<WriteAck, RestoreError> {
        pre.check()?;
        let primary = self.primary.to.clone().ok_or_else(|| {
            RestoreError::PrimaryUnmapped(
                self.primary
                    .from
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            )
        })?;
        // A secondary that is unavailable and was not re-picked restores as None.
        let secondary = self.secondary.to.clone().filter(|s| *s != primary);
        let snap = profile.read()?;
        let p = &self.doc.preferences;

        let mut settings: SettingsSection = snap.typed(Section::Settings)?;
        apply_portable(&mut settings, p);

        let mut bible: BibleSection = snap.typed(Section::Bible)?;
        bible.translation_selection = Some(TranslationSelection {
            version: 1,
            primary: primary.to_string(),
            secondary: secondary.as_ref().map(ToString::to_string),
        });
        bible.book_display_overrides = sections::normalize_overrides(&p.book_display_overrides)
            .map_err(|reason| sections::SectionError {
                section: Section::Bible,
                reason,
            })?;

        let mut themes: ThemesSection = snap.typed(Section::Themes)?;
        append_copies(&mut themes, &p.custom_themes)?;

        let changes = vec![
            (
                Section::Settings,
                sections::encode(Section::Settings, &settings)?,
            ),
            (Section::Bible, sections::encode(Section::Bible, &bible)?),
            (Section::Themes, sections::encode(Section::Themes, &themes)?),
        ];
        Ok(profile.write(expected_revision, changes)?)
    }
}

fn append_copies(
    themes: &mut ThemesSection,
    incoming: &[Map<String, Value>],
) -> Result<(), RestoreError> {
    if themes.custom.len() + incoming.len() > MAX_THEMES {
        return Err(RestoreError::TooManyThemes);
    }
    for t in incoming {
        let mut copy = t.clone();
        copy.insert("id".into(), Value::String(uuid::Uuid::new_v4().to_string()));
        copy.insert("builtin".into(), Value::Bool(false));
        themes.custom.push(copy);
    }
    Ok(())
}

/// DATA-65: append themes from a `rhema.themes` document; no preconditions.
pub fn import_themes(
    profile: &mut Profile,
    expected_revision: u64,
    incoming: &[Map<String, Value>],
) -> Result<WriteAck, RestoreError> {
    let snap = profile.read()?;
    let mut themes: ThemesSection = snap.typed(Section::Themes)?;
    append_copies(&mut themes, incoming)?;
    Ok(profile.write(
        expected_revision,
        vec![(Section::Themes, sections::encode(Section::Themes, &themes)?)],
    )?)
}
