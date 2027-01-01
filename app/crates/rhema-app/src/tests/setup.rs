//! The first start of a small Rhema: it comes with one Bible and gets the rest by itself, here from
//! a server on this computer.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rhema_bible::pack;
use rhema_bible::write::TranslationText;
use rhema_core::canon;
use rhema_library::{Item, Kind, Site, publish};
use rhema_ui::setup::Stage;
use rhema_ui::AppState;
use rune::{Env, Key, Runtime};

use super::home::{Home, code, pass, quit, until};
use super::{click, press, settle};
use crate::services::setup::{FOLDER, Source};

fn bible(name: &str, john: &str) -> Vec<u8> {
    let text = TranslationText {
        code: code(name),
        title: format!("{name} Bible"),
        native_title: None,
        language: "en".into(),
        license: "test".into(),
        public_domain: true,
        books: canon::BOOKS.iter().map(|b| (b.english.to_owned(), b.usfm.to_owned())).collect(),
        verses: vec![(1, 1, 1, format!("{name} beginning")), (43, 11, 35, john.into())],
        inputs: Default::default(),
    };
    pack::pack(&text).unwrap()
}

fn singers(list: &str) -> Item {
    Item { kind: Kind::Singers, name: "singers.txt".into(), file: "singers.xz".into(), bytes: pack::squeeze(list.as_bytes()).unwrap() }
}

/// The lists of singers on the disk.
fn lists(home: &Home) -> Vec<String> {
    let files = std::fs::read_dir(home.data().join(FOLDER)).unwrap().flatten().map(|f| f.path());
    files.filter(|f| f.extension().is_some_and(|e| e == "txt")).map(|f| std::fs::read_to_string(f).unwrap()).collect()
}

/// Serves `folder` while `up`; otherwise it hangs up at once.
fn serve(folder: PathBuf, up: Arc<AtomicBool>) -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let mut s = s.unwrap();
            if !up.load(Ordering::SeqCst) {
                continue;
            }
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut b = [0];
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            let head = String::from_utf8(head).unwrap();
            let file = head.split(' ').nth(1).unwrap().trim_start_matches('/');
            let answer = match std::fs::read(folder.join(file)) {
                Ok(b) => [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", b.len()).into_bytes(), b].concat(),
                Err(_) => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
            };
            s.write_all(&answer).unwrap();
        }
    });
    Site::parse(&format!("http://127.0.0.1:{port}")).unwrap()
}

fn put(folder: &Path, hymnals: &Path, bibles: &[(&str, &str)]) {
    let mut items: Vec<Item> = bibles.iter().map(|(n, john)| Item { kind: Kind::Bible, name: (*n).into(), file: format!("bible-{n}.rhbible"), bytes: bible(n, john) }).collect();
    let about = rhema_songs::hymnals::latest(hymnals).unwrap();
    let bytes = pack::squeeze(&std::fs::read(hymnals.join(&about.file)).unwrap()).unwrap();
    items.push(Item { kind: Kind::Hymnals, name: about.file.clone(), file: format!("{}.xz", about.file), bytes });
    // Made before the list that comes with Rhema, so no other test sees it.
    let n = bibles.len();
    items.push(singers(&format!("# 2020-01-0{n}\n@Gospel\tAda River\nDawn {n}\n")));
    publish(folder, "2026-12-31", &items, Some(serde_json::to_value(&about).unwrap())).unwrap();
}

fn open(home: &Home, site: &Site) -> Runtime<AppState> {
    let pack = home.path("KJV.rhbible");
    std::fs::write(&pack, bible("KJV", "Jesus wept.")).unwrap();
    let library = Source { pack: Some(pack), site: Some(site.clone()) };
    let setup = crate::Setup { data: Some(home.config()), library, ..Default::default() };
    let mut rt = crate::app(setup, |_| None).headless_runtime((1512.0, 945.0), Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

fn launch(home: &Home, site: &Site) -> Runtime<AppState> {
    let mut rt = open(home, site);
    until(&mut rt, "settings", |s| s.ui.data.loaded && s.songs.loaded);
    rt
}

fn codes(s: &AppState) -> Vec<String> {
    s.bible().translations().iter().map(ToString::to_string).collect()
}

#[test]
fn the_first_start_brings_everything_in_and_nobody_has_to_wait() {
    let home = Home::new();
    let (folder, books) = (home.path("site"), home.path("books"));
    super::songs::publish_hymnals(&books, "Boats upon the water");
    put(&folder, &books, &[("KJV", "Jesus wept."), ("NIV", "Jesus wept!")]);
    let up = Arc::new(AtomicBool::new(false));
    let site = serve(folder.clone(), up.clone());

    // Without internet the desk is there with the one Bible, behind the screen that says so.
    let mut rt = launch(&home, &site);
    until(&mut rt, "it says there is no internet", |s| s.setup.stage == Stage::Offline);
    assert!(rt.state.setup.open && rt.find("setup-start").is_some());
    assert_eq!(codes(&rt.state), ["KJV"]);
    let preview = rt.state.core.preview;
    press(&mut rt, Key::Down, false);
    assert_eq!(rt.state.core.preview, preview, "no key reaches the covered desk");
    click(&mut rt, "setup-start");
    assert!(!rt.state.setup.open);

    // The internet is back; Update does not wait for the next try.
    up.store(true, Ordering::SeqCst);
    rt.update(|s, _| rhema_ui::settings::open(s, rhema_ui::settings::Section::Hymnals));
    settle(&mut rt);
    click(&mut rt, "library-update");
    until(&mut rt, "everything", |s| s.setup.stage == Stage::Rest && s.songs.library.books.len() == 2);
    assert_eq!(codes(&rt.state), ["KJV", "NIV"]);
    assert_eq!(rt.state.setup.version.as_ref().unwrap().0, 1);
    assert_eq!(rt.state.bible().keyword_search(&code("NIV"), "wept", 5).len(), 1);
    quit(rt);

    // Next time it is all there at once, and nothing asks for the internet.
    up.store(false, Ordering::SeqCst);
    let mut rt = launch(&home, &site);
    pass(&mut rt, 100);
    assert!(!rt.state.setup.open);
    assert_eq!(rt.state.setup.stage, Stage::Rest);
    assert_eq!(codes(&rt.state), ["KJV", "NIV"]);

    // A corrected Bible replaces the old text while Rhema is open.
    up.store(true, Ordering::SeqCst);
    put(&folder, &books, &[("KJV", "Jesus wept."), ("NIV", "Jesus burst into tears.")]);
    rt.update(|s, _| rhema_ui::setup::update(s));
    until(&mut rt, "the correction", |s| s.setup.version.as_ref().is_some_and(|v| v.0 == 2));
    let john = rhema_core::PassageRef::new(43, 11, 35).unwrap();
    assert_eq!(&*rt.state.bible().text(&code("NIV"), john).unwrap(), "Jesus burst into tears.");
    let packs = std::fs::read_dir(home.data().join(FOLDER)).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "rhbible")).count();
    assert_eq!(packs, 2, "the old text is gone from the disk");
}

#[test]
fn the_translation_of_the_previous_rhema_is_used_once_it_arrives() {
    let home = Home::new();
    let (folder, books) = (home.path("site"), home.path("books"));
    super::songs::publish_hymnals(&books, "Boats upon the water");
    put(&folder, &books, &[("KJV", "Jesus wept."), ("NIV", "Jesus wept!")]);
    std::fs::create_dir_all(home.old_app()).unwrap();
    std::fs::write(home.old_app().join("settings.json"), "{}").unwrap();
    std::fs::write(home.old_app().join("bible.json"), r#"{"translationSelection":{"version":1,"code":"NIV"}}"#).unwrap();
    let up = Arc::new(AtomicBool::new(false));
    let site = serve(folder, up.clone());

    let mut rt = open(&home, &site);
    until(&mut rt, "it says there is no internet", |s| s.setup.stage == Stage::Offline);
    click(&mut rt, "setup-start");
    click(&mut rt, "import-ok");
    until(&mut rt, "the summary", |s| super::home::dialog(s) == Some("summary"));
    click(&mut rt, "summary-ok");
    assert_eq!(super::home::dialog(&rt.state), None, "it does not ask for one of a single Bible");
    assert_eq!(rt.state.core.primary, code("KJV"));

    up.store(true, Ordering::SeqCst);
    rt.update(|s, _| rhema_ui::setup::update(s));
    until(&mut rt, "the old choice", |s| s.core.primary == code("NIV"));
    until(&mut rt, "everything", |s| s.setup.stage == Stage::Rest);
    quit(rt);
    let rt = launch(&home, &site);
    assert_eq!(rt.state.core.primary, code("NIV"));
}

#[test]
fn a_newer_list_of_singers_comes_by_itself_but_never_during_a_service() {
    let home = Home::new();
    let (folder, books) = (home.path("site"), home.path("books"));
    super::songs::publish_hymnals(&books, "Boats upon the water");
    put(&folder, &books, &[("KJV", "Jesus wept.")]);
    let up = Arc::new(AtomicBool::new(true));
    let site = serve(folder.clone(), up.clone());
    let mut rt = launch(&home, &site);
    until(&mut rt, "everything", |s| s.setup.stage == Stage::Rest && s.setup.version.is_some());
    assert_eq!(lists(&home), ["# 2020-01-01\n@Gospel\tAda River\nDawn 1\n"]);
    quit(rt);

    // Live from the start: the new list waits, though there is one.
    publish(&folder, "2027-01-02", &[singers("# 2020-02-02\n@Gospel\tAda River\nDusk\n")], None).unwrap();
    up.store(false, Ordering::SeqCst);
    let mut rt = launch(&home, &site);
    rt.update(|s, _| s.core.on_air = true);
    settle(&mut rt);
    up.store(true, Ordering::SeqCst);
    pass(&mut rt, 500);
    assert!(lists(&home)[0].contains("Dawn 1"));
    rt.update(|s, _| s.core.on_air = false);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !lists(&home).iter().any(|l| l.contains("Dusk")) {
        assert!(std::time::Instant::now() < end, "the new list did not come");
        pass(&mut rt, 50);
    }
    pass(&mut rt, 200);
    assert_eq!(lists(&home).len(), 1, "the old list is gone");
    assert_eq!(rt.state.setup.version.as_ref().unwrap().0, 1, "nothing else is fetched unasked");
    assert_eq!(codes(&rt.state), ["KJV"]);
    quit(rt);

    // A damaged list changes nothing.
    publish(&folder, "2027-01-03", &[singers("<html>")], None).unwrap();
    let mut rt = launch(&home, &site);
    pass(&mut rt, 500);
    assert!(lists(&home)[0].contains("Dusk"));
}
