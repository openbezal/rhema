//! Settings: saved, loaded, protected when unreadable, exported and imported.

use std::fs;

use rhema_core::Action;
use rhema_store::profile::PROFILE_FILE;
use rhema_store::sections::{BibleSection, Section, SettingsSection};
use rhema_ui::data::{self, DataRequest, RemoteSettings};

use super::click;
use super::home::{Home, act, code, dialog, pass, quit, toast, until};

#[test]
fn settings_survive_a_restart_but_follow_starts_off() {
    let home = Home::new();
    let mut rt = home.launch();
    for a in [
        Action::TranslationSet(code("ESV")),
        Action::SecondarySet(Some(code("NIV"))),
        Action::AutoSet(true),
        Action::DetectThreshold(700),
        Action::FollowSet(true),
    ] {
        act(&mut rt, a);
    }
    quit(rt);

    let rt = home.launch();
    let c = &rt.state.core;
    assert_eq!((&c.primary, &c.secondary), (&code("ESV"), &Some(code("NIV"))));
    assert_eq!((c.auto, c.detect_threshold, c.follow, c.on_air), (true, 700, false, false));
    assert_eq!(dialog(&rt.state), None);
}

#[test]
fn quick_edits_save_once_and_the_last_wins() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::DetectThreshold(700));
    act(&mut rt, Action::DetectThreshold(900));
    pass(&mut rt, 900);
    let saved = home.profile();
    assert_eq!(saved.revision, 1, "one write");
    let s: SettingsSection = saved.typed(Section::Settings).unwrap();
    assert_eq!(s.confidence_threshold, 0.9);
    quit(rt);
    assert_eq!(home.profile().revision, 1, "nothing more to write at quit");
}

#[test]
fn a_launch_without_changes_writes_nothing() {
    let home = Home::new();
    quit(home.launch());
    quit(home.launch());
    assert_eq!(home.profile().revision, 0);
}

#[test]
fn unreadable_settings_are_never_overwritten_until_the_operator_resets_them() {
    let home = Home::new();
    fs::create_dir_all(home.data()).unwrap();
    let file = home.data().join(PROFILE_FILE);
    let junk = b"this is not a database, but it may matter to someone".to_vec();
    fs::write(&file, &junk).unwrap();

    let mut rt = home.launch();
    assert!(rt.find("settings-unreadable").is_some(), "the banner is up");
    act(&mut rt, Action::DetectThreshold(700));
    act(&mut rt, Action::TranslationSet(code("ESV")));
    pass(&mut rt, 700);
    assert_eq!(fs::read(&file).unwrap(), junk);
    quit(rt);
    assert_eq!(fs::read(&file).unwrap(), junk);

    let mut rt = home.launch();
    act(&mut rt, Action::DetectThreshold(700));
    click(&mut rt, "export-readable");
    rt.resolve_file_dialog(Some(home.path("rescued.json"))).unwrap();
    until(&mut rt, "the export answer", |s| toast(s).contains("not saved"));
    assert!(!home.path("rescued.json").exists(), "nothing readable, so no file");

    click(&mut rt, "reset-settings");
    assert_eq!(dialog(&rt.state), Some("reset"));
    click(&mut rt, "reset-ok");
    until(&mut rt, "reset", |s| s.ui.data.unreadable.is_none());
    quit(rt);
    let kept = fs::read_dir(home.data())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().contains(".unreadable-"))
        .expect("the old file is kept");
    assert_eq!(fs::read(kept).unwrap(), junk);
    let s: SettingsSection = home.profile().typed(Section::Settings).unwrap();
    assert_eq!(s.confidence_threshold, 0.7, "the new file starts from the desk");
}

#[test]
fn a_missing_translation_is_asked_about_not_guessed() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::TranslationSet(code("ESV")));
    quit(rt);
    // The same profile, as if ESV had since been removed.
    let mut p = match rhema_store::Profile::open(&home.data().join(PROFILE_FILE)) {
        rhema_store::OpenOutcome::Ready(p) => p,
        other => panic!("{other:?}"),
    };
    let snap = p.read().unwrap();
    let mut map = snap.get(Section::Bible).unwrap().clone();
    map["translation_selection"]["primary"] = "AMP".into();
    p.write(snap.revision, vec![(Section::Bible, map)]).unwrap();
    p.close().unwrap();

    let mut rt = home.launch();
    until(&mut rt, "the question", |s| dialog(s) == Some("choose"));
    // Other changes do not settle it.
    act(&mut rt, Action::AutoSet(true));
    pass(&mut rt, 700);
    let b: BibleSection = home.profile().typed(Section::Bible).unwrap();
    assert_eq!(b.translation_selection.unwrap().primary, "AMP");
    click(&mut rt, "choose-KJV");
    assert_eq!(dialog(&rt.state), None);
    quit(rt);
    let b: BibleSection = home.profile().typed(Section::Bible).unwrap();
    assert_eq!(b.translation_selection.unwrap().primary, "KJV");
}

#[test]
fn preferences_go_out_and_come_back_in() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::TranslationSet(code("NIV")));
    act(&mut rt, Action::DetectThreshold(650));
    rt.update(|_, tx| data::save_preferences(tx));
    super::settle(&mut rt);
    let file = home.path("mine.json");
    rt.resolve_file_dialog(Some(file.clone())).unwrap();
    until(&mut rt, "export", |s| toast(s) == "Settings saved to a file");
    act(&mut rt, Action::TranslationSet(code("KJV")));
    act(&mut rt, Action::DetectThreshold(900));

    super::feed(&mut rt, rhema_core::Input::OutputsAvailable(true));
    act(&mut rt, Action::LiveSet(true));
    rt.update(|s, _| data::import_file(s, home.path("mine.json"), None));
    until(&mut rt, "refusal on air", |s| toast(s).contains("Go off air first"));
    act(&mut rt, Action::LiveSet(false));
    rt.update(|s, _| data::import_file(s, home.path("mine.json"), None));
    until(&mut rt, "import", |s| s.core.detect_threshold == 650);
    assert_eq!(rt.state.core.primary, code("NIV"));

    // A file from a computer with another Bible asks for one that is here.
    let other = fs::read_to_string(&file).unwrap().replace("\"NIV\"", "\"AMP\"");
    fs::write(home.path("other.json"), other).unwrap();
    rt.update(|s, _| data::import_file(s, home.path("other.json"), None));
    until(&mut rt, "the question", |s| dialog(s) == Some("choose"));
    click(&mut rt, "choose-ESV");
    until(&mut rt, "import", |s| s.core.primary == code("ESV"));
    quit(rt);
}

#[test]
fn diagnostics_never_contain_the_keys() {
    let home = Home::new();
    let (key, token) = ("dg-SECRET-0123456789abcdef", "tok-SECRET-0123456789");
    crate::services::keys::write(&home.keys, crate::services::keys::DEEPGRAM_KEY, key).unwrap();
    crate::services::keys::write(&home.keys, crate::services::keys::REMOTE_TOKEN, token).unwrap();
    fs::create_dir_all(home.path("logs")).unwrap();
    fs::write(home.path("logs").join("rhema.log"), format!("odd line with {key} and {token}\n")).unwrap();
    let mut rt = home.launch();
    let file = home.path("diag.txt");
    rt.update(|s, _| data::ask(s, DataRequest::ExportDiagnostics(home.path("diag.txt"))));
    until(&mut rt, "diagnostics", |s| toast(s) == "Diagnostics saved");
    let text = fs::read_to_string(file).unwrap();
    assert!(text.starts_with(rhema_diag::PRIVACY_NOTICE));
    assert!(text.contains("on_air"), "status is included");
    assert!(!text.contains("SECRET"), "{text}");
}

#[test]
fn a_second_rhema_says_it_does_not_save() {
    let home = Home::new();
    let first = home.launch();
    let mut second = home.open();
    until(&mut second, "the banner", |s| s.ui.data.not_saving.is_some());
    quit(second);
    quit(first);
}

#[test]
fn remote_settings_are_remembered_and_off_by_default() {
    let home = Home::new();
    let mut rt = home.launch();
    assert!(!rt.state.ui.data.remote.on() && !rt.state.ui.data.remote.other_devices);
    let mine = RemoteSettings {
        http_port: 0,
        osc_port: 0,
        http: true,
        ..RemoteSettings::default()
    };
    let set = mine.clone();
    rt.update(|s, _| data::set_remote(s, set));
    quit(rt);
    let mut rt = home.launch();
    until(&mut rt, "saved remote settings", |s| s.ui.data.remote == mine);
    quit(rt);
}
