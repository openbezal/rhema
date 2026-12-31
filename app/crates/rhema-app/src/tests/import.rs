//! The one-time import from the previous Rhema.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rhema_store::profile::PROFILE_FILE;
use rhema_ui::data::{Dialog, SummaryKind};

use super::click;
use super::home::{Home, code, crash, dialog, quit, until};
use crate::services::keys;

const SECRET: &str = "dg-SECRET-legacy-0123456789abcdef";

fn plant(home: &Home) -> BTreeMap<PathBuf, Vec<u8>> {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rhema-store/tests/fixtures/legacy");
    fs::create_dir_all(home.old_app()).unwrap();
    for f in ["settings.json", "bible.json", "broadcast-themes.json"] {
        fs::copy(from.join(f), home.old_app().join(f)).unwrap();
    }
    contents(home)
}

fn contents(home: &Home) -> BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(home.old_app())
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| (p.clone(), fs::read(p).unwrap()))
        .collect()
}

fn no_secret_on_disk(home: &Home) {
    // A save in progress may rename a file under us; look at everything again when it does.
    let clean = (0..20).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        scan(&home.data()).is_ok()
    });
    assert!(clean, "the data folder never settled");
}

fn scan(dir: &Path) -> std::io::Result<()> {
    for f in fs::read_dir(dir)? {
        let path = f?.path();
        if path.is_dir() {
            scan(&path)?;
            continue;
        }
        let bytes = fs::read(path)?;
        assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
    }
    Ok(())
}

#[test]
fn import_with_the_key_ticked() {
    let home = Home::new();
    let before = plant(&home);
    let mut rt = home.open();
    until(&mut rt, "the offer", |s| dialog(s) == Some("import"));
    assert!(matches!(
        rt.state.ui.data.dialog(),
        Some(Dialog::Import {
            has_key: true,
            move_key: false,
            later: false
        })
    ));
    click(&mut rt, "move-key");
    click(&mut rt, "import-ok");
    until(&mut rt, "the summary", |s| dialog(s) == Some("summary"));
    match rt.state.ui.data.dialog() {
        Some(Dialog::ImportSummary(l)) => {
            assert!(l.iter().any(|l| l.what == "Deepgram key" && l.kind == SummaryKind::Kept));
            assert!(l.iter().all(|l| !l.note.contains(SECRET)));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(keys::read(&home.keys, keys::DEEPGRAM_KEY).unwrap().as_deref(), Some(SECRET));
    assert_eq!(rt.state.core.detect_threshold, 850);
    assert!(rt.state.core.auto);
    click(&mut rt, "summary-ok");
    // The old numeric translation is not trusted.
    assert_eq!(dialog(&rt.state), Some("choose"));
    click(&mut rt, "choose-ESV");
    quit(rt);
    assert_eq!(contents(&home), before, "the old files are untouched");
    no_secret_on_disk(&home);

    let rt = home.launch();
    assert_eq!((dialog(&rt.state), &rt.state.core.primary), (None, &code("ESV")));
}

#[test]
fn the_key_stays_where_it_is_unless_ticked() {
    let home = Home::new();
    plant(&home);
    let mut rt = home.open();
    until(&mut rt, "the offer", |s| dialog(s) == Some("import"));
    click(&mut rt, "import-ok");
    until(&mut rt, "the summary", |s| dialog(s) == Some("summary"));
    assert_eq!(keys::read(&home.keys, keys::DEEPGRAM_KEY).unwrap(), None);
    quit(rt);
    no_secret_on_disk(&home);
}

#[test]
fn the_offer_returns_after_a_crash_and_goes_after_an_answer() {
    let home = Home::new();
    let before = plant(&home);
    let mut rt = home.open();
    until(&mut rt, "the offer", |s| dialog(s) == Some("import"));
    crash(rt);
    assert!(home.data().join(PROFILE_FILE).exists());
    let mut rt = home.open();
    until(&mut rt, "the offer again", |s| dialog(s) == Some("import"));
    click(&mut rt, "import-fresh");
    until(&mut rt, "settings", |s| s.ui.data.loaded);
    quit(rt);
    let mut rt = home.launch();
    super::home::pass(&mut rt, 100);
    assert_eq!(dialog(&rt.state), None);
    assert_eq!(contents(&home), before);
    quit(rt);
}

#[test]
fn the_import_can_wait_and_then_replaces_only_settings() {
    let home = Home::new();
    let mut rt = home.launch();
    rt.update(|s, _| rhema_ui::settings::set_one_click(s, true));
    quit(rt);
    let before = plant(&home);

    let mut rt = home.launch();
    assert_eq!(dialog(&rt.state), None, "a profile in use is not offered it");
    assert!(rt.state.ui.data.old_app);
    for go in [false, true] {
        rt.update(|s, _| rhema_ui::data::open_old_import(s));
        until(&mut rt, "the offer", |s| dialog(s) == Some("import"));
        assert!(rt.state.ui.one_click_live, "nothing happens before the answer");
        if go {
            click(&mut rt, "move-key");
        }
        click(&mut rt, if go { "import-ok" } else { "import-fresh" });
    }
    until(&mut rt, "the summary", |s| dialog(s) == Some("summary"));
    assert_eq!(rt.state.core.detect_threshold, 850);
    assert!(rt.state.core.auto);
    assert_eq!(keys::read(&home.keys, keys::DEEPGRAM_KEY).unwrap().as_deref(), Some(SECRET));
    click(&mut rt, "summary-ok");
    quit(rt);
    assert_eq!(contents(&home), before);
    no_secret_on_disk(&home);
    assert!(!home.data().join("import.sqlite3").exists());
}

#[test]
fn old_themes_come_along_and_the_one_in_use_stays_in_use() {
    let home = Home::new();
    plant(&home);
    let mut rt = home.open();
    until(&mut rt, "the offer", |s| dialog(s) == Some("import"));
    click(&mut rt, "import-ok");
    until(&mut rt, "the summary", |s| dialog(s) == Some("summary"));
    let Some(Dialog::ImportSummary(lines)) = rt.state.ui.data.dialog() else { panic!() };
    let kind = |name: &str| lines.iter().find(|l| l.what.contains(name)).map(|l| l.kind);
    assert_eq!((kind("Vespers"), kind("Half Finished")), (Some(SummaryKind::Kept), Some(SummaryKind::Skipped)));
    click(&mut rt, "summary-ok");
    click(&mut rt, "choose-ESV");
    let own = |s: &rhema_ui::AppState| s.services.themes.all().iter().filter(|t| !t.builtin).map(|t| (t.id.clone(), t.name.clone())).collect::<Vec<_>>();
    let vespers = own(&rt.state);
    assert_eq!(vespers.len(), 1);
    assert_eq!(vespers[0].1, "Vespers");
    assert_eq!(rt.state.core.main_theme.as_deref(), Some("Vespers"));

    // Doing it again adds nothing.
    rt.update(|s, _| rhema_ui::data::open_old_import(s));
    until(&mut rt, "the offer", |s| dialog(s) == Some("import"));
    click(&mut rt, "import-ok");
    until(&mut rt, "the summary", |s| dialog(s) == Some("summary"));
    super::home::pass(&mut rt, 50);
    assert_eq!(own(&rt.state), vespers);
}
