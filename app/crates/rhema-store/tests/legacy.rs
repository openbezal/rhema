//! Migration from fixtures shaped like the Tauri app's real `tauri-plugin-store` files
//! (`src/stores/settings-store.ts`, `bible-store.ts`, `broadcast-store.ts`, `types/broadcast.ts`).

use std::fs;
use std::path::{Path, PathBuf};

use rhema_core::TranslationCode;
use rhema_store::legacy::{self, ItemStatus, LegacyContext, LegacyFile, LegacyPlan, gain_to_db};
use rhema_store::profile::{OpenOutcome, PROFILE_FILE, Profile};
use rhema_store::sections::{
    BibleSection, OnboardingSection, Section, SelectionResolution, SettingsSection, ThemesSection,
};
use serde_json::{Map, Value};

const SECRET: &str = "dg-SECRET-legacy-0123456789abcdef";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy")
}

fn old_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for f in ["settings.json", "bible.json", "broadcast-themes.json"] {
        fs::copy(fixtures().join(f), d.path().join(f)).unwrap();
    }
    d
}

fn convert(t: &Map<String, Value>) -> Result<(Map<String, Value>, Option<String>), String> {
    if !t.contains_key("resolution") {
        return Err("missing resolution".into());
    }
    let mut out = Map::new();
    out.insert("schema_version".into(), Value::from(1));
    out.insert("id".into(), t.get("id").cloned().unwrap_or(Value::Null));
    out.insert("name".into(), t.get("name").cloned().unwrap_or(Value::Null));
    out.insert("resolution".into(), t["resolution"].clone());
    Ok((out, None))
}

fn codes(c: &[&str]) -> Vec<TranslationCode> {
    c.iter().map(|x| TranslationCode::new(x).unwrap()).collect()
}

fn make_plan(dir: &Path, devices: &[String]) -> LegacyPlan {
    let files = legacy::find(dir).expect("old files found");
    let installed = codes(&["KJV", "ESV", "NIV"]);
    legacy::plan(
        &files,
        &LegacyContext {
            input_devices: devices,
            installed: &installed,
            more_coming: false,
            convert_theme: &convert,
            builtin_theme: |_| None,
        },
    )
}

fn status(plan: &LegacyPlan, field: &str) -> ItemStatus {
    plan.summary
        .iter()
        .find(|i| i.field == field)
        .unwrap_or_else(|| panic!("{field} missing from {:#?}", plan.summary))
        .status
}

fn fresh_profile(dir: &Path) -> Profile {
    match Profile::open(&dir.join(PROFILE_FILE)) {
        OpenOutcome::Created(p) => p,
        other => panic!("{other:?}"),
    }
}

#[test]
fn gain_mapping() {
    assert_eq!(gain_to_db(0.0), Some(-20.0));
    assert_eq!(gain_to_db(1.0), Some(0.0));
    assert!((gain_to_db(2.0).unwrap() - 6.0206).abs() < 1e-3);
    assert_eq!(gain_to_db(1000.0), Some(20.0));
    assert_eq!(gain_to_db(0.001), Some(-20.0));
    assert_eq!(gain_to_db(-1.0), None);
    assert_eq!(gain_to_db(f64::NAN), None);
}

#[test]
fn plan_lists_every_field_and_leaks_no_secret() {
    let old = old_dir();
    let plan = make_plan(
        old.path(),
        &["MacBook Pro Microphone".into(), "USB Audio".into()],
    );
    assert!(
        (plan.settings.gain_db - 3.5218).abs() < 1e-3,
        "{}",
        plan.settings.gain_db
    );
    assert!(plan.settings.auto_live);
    assert_eq!(plan.settings.confidence_threshold, 0.85);
    assert_eq!(plan.settings.cooldown_ms, 3000);
    assert_eq!(plan.settings.stt_provider, "deepgram");
    let dev = plan.settings.device.as_ref().unwrap();
    assert_eq!(
        (dev.name.as_str(), dev.confirmed, dev.key.as_deref()),
        ("MacBook Pro Microphone", false, None)
    );
    assert_eq!(plan.onboarding, Some(true));
    assert_eq!(plan.deepgram_key.as_ref().map(|k| k.expose()), Some(SECRET));

    assert_eq!(status(&plan, "gain"), ItemStatus::Adjusted);
    assert_eq!(status(&plan, "autoMode"), ItemStatus::Imported);
    assert_eq!(status(&plan, "confidenceThreshold"), ItemStatus::Imported);
    assert_eq!(status(&plan, "cooldownMs"), ItemStatus::Imported);
    assert_eq!(status(&plan, "audioDeviceId"), ItemStatus::Confirm);
    assert_eq!(status(&plan, "deepgramApiKey"), ItemStatus::Confirm);
    assert_eq!(status(&plan, "openaiApiKey"), ItemStatus::Skipped);
    assert_eq!(status(&plan, "onboardingComplete"), ItemStatus::Imported);
    assert_eq!(status(&plan, "sttProvider"), ItemStatus::Adjusted);
    assert_eq!(status(&plan, "activeTranslationId"), ItemStatus::Skipped);
    assert_eq!(status(&plan, "theme \"Vespers\""), ItemStatus::Imported);
    assert_eq!(
        status(&plan, "theme \"Half Finished\""),
        ItemStatus::Skipped
    );
    assert!(
        plan.summary
            .iter()
            .all(|i| !i.field.contains("Classic Dark")),
        "built-ins are skipped silently"
    );
    assert_eq!(status(&plan, "outputs"), ItemStatus::Skipped);
    assert_eq!(plan.themes.len(), 1);

    let printed = format!("{plan:?}");
    assert!(!printed.contains(SECRET), "Debug output leaks the key");
    assert!(!printed.contains("sk-legacy-unused-key"));
}

#[test]
fn device_is_not_matched_when_absent_or_ambiguous() {
    let old = old_dir();
    let plan = make_plan(old.path(), &["USB Audio".into()]);
    assert_eq!(plan.settings.device, None);
    assert_eq!(status(&plan, "audioDeviceId"), ItemStatus::Skipped);
    let twice = vec![
        "MacBook Pro Microphone".to_owned(),
        "MacBook Pro Microphone".to_owned(),
    ];
    let plan = make_plan(old.path(), &twice);
    assert_eq!(plan.settings.device, None);
}

#[test]
fn apply_with_consent_writes_one_transaction_and_returns_the_key() {
    let old = old_dir();
    let before: Vec<Vec<u8>> = ["settings.json", "bible.json", "broadcast-themes.json"]
        .iter()
        .map(|f| fs::read(old.path().join(f)).unwrap())
        .collect();
    let app = tempfile::tempdir().unwrap();
    let mut profile = fresh_profile(app.path());
    let plan = make_plan(old.path(), &["MacBook Pro Microphone".into()]);
    let applied = legacy::apply(plan, &mut profile, true).unwrap();
    assert_eq!(applied.ack.revision, 1, "one transaction");
    assert_eq!(
        applied.key_to_store.as_ref().map(|k| k.expose()),
        Some(SECRET)
    );
    let key_item = applied
        .summary
        .iter()
        .find(|i| i.field == "deepgramApiKey")
        .unwrap();
    assert_eq!(key_item.status, ItemStatus::Imported);
    assert!(key_item.note.contains("delete the old app's data"));
    assert!(applied.summary.iter().all(|i| !i.note.contains(SECRET)));

    let snap = profile.read().unwrap();
    let s: SettingsSection = snap.typed(Section::Settings).unwrap();
    assert!((s.gain_db - 3.5218).abs() < 1e-3);
    let b: BibleSection = snap.typed(Section::Bible).unwrap();
    assert!(
        matches!(
            BibleSection::resolve(Some(&b), &codes(&["KJV", "ESV"])),
            SelectionResolution::NeedsChoice { .. }
        ),
        "no preselection from the old numeric id"
    );
    let t: ThemesSection = snap.typed(Section::Themes).unwrap();
    assert_eq!(t.custom.len(), 1);
    assert_eq!(t.custom[0]["name"], "Vespers");
    let o: OnboardingSection = snap.typed(Section::Onboarding).unwrap();
    assert!(o.complete);
    assert!(snap.get(Section::Outputs).is_none());
    profile.close().unwrap();

    // The key never reached the profile file.
    for entry in fs::read_dir(app.path()).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
    }
    // Old files are byte-identical.
    let after: Vec<Vec<u8>> = ["settings.json", "bible.json", "broadcast-themes.json"]
        .iter()
        .map(|f| fs::read(old.path().join(f)).unwrap())
        .collect();
    assert_eq!(before, after);
}

#[test]
fn without_consent_the_key_stays_behind() {
    let old = old_dir();
    let app = tempfile::tempdir().unwrap();
    let mut profile = fresh_profile(app.path());
    let applied = legacy::apply(make_plan(old.path(), &[]), &mut profile, false).unwrap();
    assert!(applied.key_to_store.is_none());
    assert_eq!(
        applied
            .summary
            .iter()
            .find(|i| i.field == "deepgramApiKey")
            .unwrap()
            .status,
        ItemStatus::Skipped
    );
}

#[test]
fn import_runs_only_on_a_fresh_profile() {
    let old = old_dir();
    let app = tempfile::tempdir().unwrap();
    let mut profile = fresh_profile(app.path());
    legacy::apply(make_plan(old.path(), &[]), &mut profile, false).unwrap();
    assert!(matches!(
        legacy::apply(make_plan(old.path(), &[]), &mut profile, false),
        Err(legacy::LegacyError::NotFresh)
    ));
}

#[test]
fn missing_and_broken_files() {
    let empty = tempfile::tempdir().unwrap();
    assert!(
        legacy::find(empty.path()).is_none(),
        "no offer without old files"
    );

    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("settings.json"), b"{ truncated").unwrap();
    fs::copy(fixtures().join("bible.json"), d.path().join("bible.json")).unwrap();
    let files = legacy::find(d.path()).unwrap();
    assert!(matches!(files.settings, LegacyFile::Unreadable(_)));
    assert_eq!(files.themes, LegacyFile::Absent);
    let installed = codes(&["KJV"]);
    let plan = legacy::plan(
        &files,
        &LegacyContext {
            input_devices: &[],
            installed: &installed,
            more_coming: false,
            convert_theme: &convert,
            builtin_theme: |_| None,
        },
    );
    assert_eq!(status(&plan, "settings.json"), ItemStatus::Skipped);
    assert_eq!(plan.settings, SettingsSection::default());

    // Invalid values fall back to defaults and are listed.
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("settings.json"),
        br#"{"gain": -3, "confidenceThreshold": 4, "cooldownMs": -1, "autoMode": "yes"}"#,
    )
    .unwrap();
    let plan = legacy::plan(
        &legacy::find(d.path()).unwrap(),
        &LegacyContext {
            input_devices: &[],
            installed: &installed,
            more_coming: false,
            convert_theme: &convert,
            builtin_theme: |_| None,
        },
    );
    assert_eq!(plan.settings, SettingsSection::default());
    for f in ["gain", "confidenceThreshold", "cooldownMs", "autoMode"] {
        assert_eq!(status(&plan, f), ItemStatus::Adjusted, "{f}");
    }

    // A translation code (if ever present) maps by code.
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("bible.json"),
        br#"{"activeTranslationId": 1, "translationSelection": {"code": "esv"}}"#,
    )
    .unwrap();
    let installed = codes(&["KJV", "ESV"]);
    let plan = legacy::plan(
        &legacy::find(d.path()).unwrap(),
        &LegacyContext {
            input_devices: &[],
            installed: &installed,
            more_coming: false,
            convert_theme: &convert,
            builtin_theme: |_| None,
        },
    );
    let sel = plan.bible.unwrap().translation_selection.unwrap();
    assert_eq!(sel.primary, "ESV");
}

#[test]
fn debug_output_of_the_old_files_never_shows_a_key() {
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("settings.json"),
        r#"{"deepgramApiKey":"dg-PLANTED-KEY","openaiApiKey":"sk-PLANTED-KEY","claudeApiKey":"ant-PLANTED-KEY","gain":1.0}"#,
    )
    .unwrap();
    let files = legacy::find(d.path()).unwrap();
    let shown = format!("{files:?} {:?}", files.settings);
    assert!(!shown.contains("PLANTED-KEY"), "{shown}");
    let plan = make_plan(d.path(), &[]);
    let shown = format!("{plan:?}");
    assert!(!shown.contains("PLANTED-KEY"), "{shown}");
}
