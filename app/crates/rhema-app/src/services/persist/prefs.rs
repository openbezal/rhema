//! The part of `Core` that is a preference, and how it maps to the profile's sections (06 §4.10).
//! Follow is never loaded or saved: it starts off on every launch.

use std::sync::Arc;

use rhema_core::feeds::ParaphraseLimits;
use rhema_core::{BookNames, ClearMode, Core, Preferences, TranslationCode};
use rhema_store::profile::{Profile, ProfileError, Snapshot};
use rhema_store::sections::{
    self, BibleSection, BookOverride, DeviceSelection, Section, SectionError, SelectionResolution,
    SettingsSection, ThemesSection, TranslationSelection,
};
use rhema_ui::settings::{Channel, MicChoice, MicOptions, Options};
use serde_json::Value;

use super::entries;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub primary: TranslationCode,
    pub secondary: Option<TranslationCode>,
    pub auto: bool,
    /// Thousandths.
    pub threshold: u16,
    pub theme: Option<Arc<str>>,
    pub limits: ParaphraseLimits,
    pub clear_mode: ClearMode,
    pub book_names: BookNames,
    pub options: Options,
}

impl Prefs {
    pub fn of(core: &Core, options: &Options) -> Self {
        Self {
            primary: core.primary.clone(),
            secondary: core.secondary.clone(),
            auto: core.auto,
            threshold: core.detect_threshold,
            theme: core.main_theme.clone(),
            limits: core.feeds.limits,
            clear_mode: core.clear_mode,
            book_names: core.book_names.clone(),
            options: options.clone(),
        }
    }
}

const CLEAR_MODE: &str = "clear_mode";
const ONE_CLICK: &str = "one_click_live";
const CHANNELS: [(Channel, &str); 4] = [
    (Channel::Auto, "auto"),
    (Channel::Left, "left"),
    (Channel::Right, "right"),
    (Channel::Both, "mix"),
];

fn clear_mode_name(m: ClearMode) -> &'static str {
    match m {
        ClearMode::Transparent => "transparent",
        ClearMode::Black => "black",
        ClearMode::Background => "background",
    }
}

fn clear_mode(name: Option<&str>) -> ClearMode {
    let all = [
        ClearMode::Transparent,
        ClearMode::Black,
        ClearMode::Background,
    ];
    all.into_iter()
        .find(|m| Some(clear_mode_name(*m)) == name)
        .unwrap_or_default()
}

/// What loading found.
pub struct Loaded {
    pub prefs: Preferences,
    pub options: Options,
    /// Why the operator must pick a translation, if they must (DATA-33).
    pub choose: Option<String>,
    /// A saved second translation that is no longer installed.
    pub missing: Option<String>,
}

/// `installed` is `None` on the sample Bible, which leaves the saved translation alone.
pub fn load(
    snap: &Snapshot,
    installed: Option<&[TranslationCode]>,
) -> Result<Loaded, SectionError> {
    let mut out = Loaded {
        prefs: Preferences::default(),
        options: Options::default(),
        choose: None,
        missing: None,
    };
    if snap.get(Section::Settings).is_some() {
        let s: SettingsSection = snap.typed(Section::Settings)?;
        out.prefs.auto = Some(s.auto_live);
        out.prefs.detect_threshold = Some((s.confidence_threshold * 1000.0).round() as u16);
        out.prefs.limits = Some(entries::limits(
            s.suggestion_capacity,
            s.suggestion_retention_ms,
        ));
        out.prefs.clear_mode = Some(clear_mode(s.extra.get(CLEAR_MODE).and_then(Value::as_str)));
        out.options = Options {
            one_click_live: s
                .extra
                .get(ONE_CLICK)
                .and_then(Value::as_bool)
                .unwrap_or(false),
            mic: MicOptions {
                device: s.device.map(|d| MicChoice {
                    id: d.key.unwrap_or_default(),
                    name: d.name,
                }),
                auto_switch: s.auto_switch,
                channel: CHANNELS
                    .iter()
                    .find(|(_, n)| *n == s.channel_mode)
                    .map_or(Channel::Auto, |(c, _)| *c),
                gain: (s.gain_db * 10.0).round() as i16,
                language: rhema_ui::settings::language(&s.language).0,
            },
        };
    }
    let themes: ThemesSection = snap.typed(Section::Themes)?;
    out.prefs.main_theme = themes.active_theme_id.map(Into::into);
    let bible = match snap.get(Section::Bible) {
        Some(_) => Some(snap.typed::<BibleSection>(Section::Bible)?),
        None => None,
    };
    out.prefs.book_names = Some(Arc::new(
        bible.iter().flat_map(|b| &b.book_display_overrides).map(|o| (o.book_number, o.label.as_str().into())).collect(),
    ));
    if let Some(installed) = installed {
        match BibleSection::resolve(bible.as_ref(), installed) {
            SelectionResolution::Ready { primary, secondary, missing_secondary } => {
                out.prefs.primary = Some(primary);
                out.prefs.secondary = Some(secondary);
                out.missing = missing_secondary;
            }
            SelectionResolution::NeedsChoice { reason } if reason == "no saved translation" => {
                out.choose = Some("Pick the one to show on screen. You can change it at any time.".into());
            }
            SelectionResolution::NeedsChoice { reason } => {
                out.choose = Some(format!("{reason}. Pick the one to show on screen instead."));
            }
            SelectionResolution::Unavailable => {}
        }
    }
    Ok(out)
}

/// Writes the fields of `new` that differ from `old` (all of them without `old`) in one step.
/// Everything else in the profile stays as it is. Returns whether anything was written.
pub fn save(profile: &mut Profile, old: Option<&Prefs>, new: &Prefs, translation: bool) -> Result<bool, ProfileError> {
    let snap = profile.read()?;
    let mut changes = Vec::new();
    let settings = |p: &Prefs| {
        (
            p.auto,
            p.threshold,
            p.limits,
            p.clear_mode,
            p.options.clone(),
        )
    };
    if old.is_none_or(|o| settings(o) != settings(new)) {
        let mut s: SettingsSection = snap.typed(Section::Settings)?;
        s.auto_live = new.auto;
        s.confidence_threshold = f32::from(new.threshold.clamp(500, 1000)) / 1000.0;
        s.suggestion_capacity = new.limits.capacity as u32;
        s.suggestion_retention_ms = u32::try_from(new.limits.retain_ms).unwrap_or(u32::MAX);
        s.extra
            .insert(CLEAR_MODE.into(), clear_mode_name(new.clear_mode).into());
        s.extra
            .insert(ONE_CLICK.into(), new.options.one_click_live.into());
        let mic = &new.options.mic;
        s.gain_db = f32::from(mic.gain) / 10.0;
        s.auto_switch = mic.auto_switch;
        s.language = mic.language.into();
        s.channel_mode = CHANNELS
            .iter()
            .find(|(c, _)| *c == mic.channel)
            .map_or("auto", |(_, n)| *n)
            .into();
        s.device = mic.device.as_ref().map(|d| DeviceSelection {
            name: d.name.clone(),
            key: (!d.id.is_empty()).then(|| d.id.clone()),
            confirmed: !d.id.is_empty(),
            fallbacks: s.device.take().map(|d| d.fallbacks).unwrap_or_default(),
        });
        changes.push((Section::Settings, sections::encode(Section::Settings, &s)?));
    }
    let moved = translation && old.is_none_or(|o| (&o.primary, &o.secondary) != (&new.primary, &new.secondary));
    let renamed = old.is_none_or(|o| o.book_names != new.book_names);
    if moved || renamed {
        let mut b: BibleSection = snap.typed(Section::Bible)?;
        if moved {
            b.translation_selection = Some(TranslationSelection {
                version: 1,
                primary: new.primary.to_string(),
                secondary: new.secondary.as_ref().map(ToString::to_string),
            });
        }
        if renamed {
            // The file keeps names by translation; Rhema uses them in every one.
            let name = |(book, label): (&u8, &Arc<str>)| BookOverride {
                translation_code: new.primary.clone(),
                book_number: *book,
                label: label.to_string(),
            };
            b.book_display_overrides = new.book_names.iter().map(name).collect();
        }
        changes.push((Section::Bible, sections::encode(Section::Bible, &b)?));
    }
    if old.is_none_or(|o| o.theme != new.theme) && new.theme.is_some() {
        let mut t: ThemesSection = snap.typed(Section::Themes)?;
        t.active_theme_id = new.theme.as_ref().map(ToString::to_string);
        changes.push((Section::Themes, sections::encode(Section::Themes, &t)?));
    }
    if changes.is_empty() {
        return Ok(false);
    }
    profile.write(snap.revision, changes)?;
    Ok(true)
}
