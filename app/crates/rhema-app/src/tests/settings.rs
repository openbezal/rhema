//! The Settings screen, driven as an operator would, and themes on the disk. Keys are made up and
//! live in a credential store in memory.

use std::fs;

use rhema_core::{Action, ClearMode, OperatorVia};
use rhema_program::theme::{FracRect, FreeBoxes, ImageFit, LayoutKind};
use rhema_program::{Background, Rgba, Theme};
use rhema_store::Profile;
use rhema_store::profile::{OpenOutcome, PROFILE_FILE};
use rhema_store::sections::{self, Section, ThemesSection};
use rhema_ui::data::{self, DataRequest, RemoteState};
use rhema_ui::settings::{self, Channel, KeyState, MicChoice, Section as Page};
use rhema_ui::{AppState, dispatch, themes};
use rune::{Key, Runtime};

use super::home::{Home, act, code, pass, quit, toast, until};
use super::{click, press, settle, text_key, v};
use crate::services::keys::{self, DEEPGRAM_KEY, REMOTE_TOKEN};
use crate::services::themes::disk::{IMAGES, VIDEOS};

const KEY: &str = "dg-SECRET-0123456789abcdef";

fn show(rt: &mut Runtime<AppState>, page: Page) {
    rt.update(|s, _| settings::open(s, page));
    settle(rt);
}

/// Replaces what is in a number's box.
fn type_in(rt: &mut Runtime<AppState>, id: &str, text: &str) {
    click(rt, id);
    assert!(rt.state.ui.settings.typing.is_some(), "{id} takes typing");
    for c in text.chars() {
        text_key(rt, &c.to_string());
    }
    press(rt, Key::Enter, false);
}

#[test]
fn every_setting_changes_the_app_at_once_and_comes_back() {
    let home = Home::new();
    let mut rt = home.launch();
    press(&mut rt, Key::Command(','), false);
    assert!(rt.state.ui.settings.is_open(), "Cmd+, opens Settings");

    show(&mut rt, Page::Verses);
    click(&mut rt, "auto-setting");
    click(&mut rt, "one-click");
    click(&mut rt, "clear-mode-2");
    click(&mut rt, "main-ESV");
    click(&mut rt, "second-NIV");
    type_in(&mut rt, "threshold", "72");
    type_in(&mut rt, "kept", "7");
    type_in(&mut rt, "kept-secs", "90");
    show(&mut rt, Page::Listening);
    click(&mut rt, "mic-auto-switch");
    click(&mut rt, "mic-channel-1");
    click(&mut rt, "language");
    press(&mut rt, Key::Escape, false);
    assert!(rt.find("language-menu").is_none() && rt.find("language").is_some(), "Escape closes the list only");
    click(&mut rt, "language");
    click(&mut rt, "language-yo");
    assert!(rt.find("language-menu").is_none());
    type_in(&mut rt, "mic-gain", "4.5");
    let pick = MicChoice { id: "coreaudio:pulpit".into(), name: "Pulpit".into() };
    rt.update(|s, _| settings::set_mic(s, |m| m.device = Some(pick.clone())));
    settle(&mut rt);

    let check = |s: &AppState| {
        let c = &s.core;
        assert!(c.auto && s.ui.one_click_live);
        assert_eq!((c.detect_threshold, c.clear_mode), (720, ClearMode::Black));
        assert_eq!((c.feeds.limits.capacity, c.feeds.limits.retain_ms), (7, 90_000));
        assert_eq!((&c.primary, &c.secondary), (&code("ESV"), &Some(code("NIV"))));
        let m = &s.ui.mic;
        assert_eq!((m.auto_switch, m.channel, m.gain, m.language), (false, Channel::Left, 45, "yo"));
        assert_eq!(m.device, Some(MicChoice { id: "coreaudio:pulpit".into(), name: "Pulpit".into() }));
    };
    check(&rt.state);
    quit(rt);
    let mut rt = home.launch();
    check(&rt.state);

    // Reset puts them back and keeps the translations.
    rt.update(|s, _| data::ask(s, DataRequest::ResetProfile));
    until(&mut rt, "the reset", |s| !s.core.auto);
    assert!(!rt.state.ui.one_click_live && rt.state.ui.mic == settings::MicOptions::default());
    assert_eq!(rt.state.core.clear_mode, ClearMode::Transparent);
    assert_eq!(rt.state.core.primary, code("ESV"));
    quit(rt);
}

/// Issue 138.
#[test]
fn a_renamed_book_is_on_screen_at_once_found_by_its_name_and_comes_back() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::PresentPassage(v(43, 3, 16)));
    let on_screen = |s: &AppState| match &s.core.live.content {
        rhema_core::LiveContent::Scripture { book, .. } => book.as_deref().map(str::to_owned),
        _ => panic!("a verse"),
    };
    assert_eq!(on_screen(&rt.state), None);
    show(&mut rt, Page::Books);
    type_in(&mut rt, "JHN", "  Johannu ");
    assert_eq!(on_screen(&rt.state).as_deref(), Some("Johannu"));
    assert_eq!(rt.state.label(v(43, 3, 16)), "Johannu 3:16");
    quit(rt);

    let mut rt = home.launch();
    assert_eq!(rt.state.label(v(43, 3, 16)), "Johannu 3:16");
    rt.update(|s, _| {
        s.ui.search = rune::TextEdit::new("johannu 3:16".to_owned());
        rhema_ui::submit_search(s);
    });
    assert_eq!(rt.state.core.preview, Some(v(43, 3, 16)));
    // Its usual name is no name of its own.
    rt.update(|s, _| settings::rename_book(s, 43, "John"));
    assert!(rt.state.core.book_names.is_empty());
    quit(rt);
}

#[test]
fn nothing_typed_or_pressed_in_settings_reaches_the_screen() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::PresentPassage(v(43, 3, 16)));
    rt.update(|s, _| {
        dispatch(s, Action::PreviewSet(v(45, 8, 28)), OperatorVia::Ui);
    });
    let before = (rt.state.core.live.clone(), rt.state.core.on_air, rt.state.core.preview);
    show(&mut rt, Page::Verses);
    click(&mut rt, "threshold");
    let every = ["l", "b", "c", "q", "s", "1", " ", "[", "]", "f", "?", "/"];
    for k in every {
        text_key(&mut rt, k);
    }
    let now = |rt: &Runtime<AppState>| (rt.state.core.live.clone(), rt.state.core.on_air, rt.state.core.preview);
    assert_eq!(now(&rt), before, "while typing");
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.ui.settings.is_open() && rt.state.ui.settings.typing.is_none(), "Escape leaves the field first");
    for k in [Key::Enter, Key::Right, Key::Left, Key::Down] {
        press(&mut rt, k, false);
    }
    for k in ["1", " ", "q", "]", "}"] {
        text_key(&mut rt, k);
    }
    assert_eq!(now(&rt), before, "with nothing focused");

    show(&mut rt, Page::Listening);
    until(&mut rt, "the key", |s| s.ui.settings.key == KeyState::Missing);
    click(&mut rt, "key-field");
    for k in every {
        text_key(&mut rt, k);
    }
    assert_eq!(now(&rt), before, "while typing a key");
    press(&mut rt, Key::Escape, false);
    press(&mut rt, Key::Escape, false);
    assert!(!rt.state.ui.settings.is_open());
    assert_eq!(now(&rt), before, "Escape closes Settings and nothing else");
    quit(rt);
}

#[test]
fn a_click_beside_the_panel_closes_settings_and_reaches_nothing_else() {
    let home = Home::new();
    let mut rt = home.launch();
    let before = (rt.state.core.live.clone(), rt.state.core.preview);
    for page in [Page::Listening, Page::About] {
        show(&mut rt, page);
        // Click tests aim at the middle of the panel, which is the gap between its two halves or
        // plain text: nothing happens.
        let (_, y) = rt.find("settings-panel").expect("the panel");
        rt.click("settings-panel");
        settle(&mut rt);
        assert!(rt.state.ui.settings.is_open(), "a click in the panel keeps it");
        rt.pointer_down(3.0, y);
        rt.pointer_up(3.0, y);
        settle(&mut rt);
        assert!(!rt.state.ui.settings.is_open(), "a click beside it closes it");
        assert_eq!((rt.state.core.live.clone(), rt.state.core.preview), before);
    }
    quit(rt);
}

#[test]
fn a_key_is_stored_used_at_once_and_never_shown() {
    let home = Home::new();
    let mut rt = home.launch();
    show(&mut rt, Page::Listening);
    until(&mut rt, "the key", |s| s.ui.settings.key == KeyState::Missing);
    click(&mut rt, "key-field");
    for c in KEY.chars() {
        text_key(&mut rt, &c.to_string());
    }
    let mut seen = format!("{:?}{:?}", rt.state.ui.settings.key_edit, rt.state.ui.data);
    click(&mut rt, "key-save");
    until(&mut rt, "the key saved", |s| s.ui.settings.key == KeyState::Saved);
    assert_eq!(keys::read(&home.keys, DEEPGRAM_KEY).unwrap().as_deref(), Some(KEY));
    assert!(rt.state.ui.settings.key_edit.is_empty(), "nothing left in the field");

    seen += &format!("{:?}{:?}{:?}", rt.state.ui.settings.key, rt.state.ui.settings.key_check, rt.state.ui.data);
    seen += toast(&rt.state);
    let (prefs, diag) = (home.path("prefs.json"), home.path("diag.txt"));
    let (a, b) = (prefs.clone(), diag.clone());
    rt.update(|s, _| data::ask(s, DataRequest::ExportDiagnostics(b)));
    until(&mut rt, "diagnostics", |s| toast(s) == "Diagnostics saved");
    rt.update(|s, _| data::ask(s, DataRequest::ExportPreferences(a)));
    until(&mut rt, "the export", |_| prefs.is_file());
    quit(rt);
    for f in files(home.path("")) {
        seen += &String::from_utf8_lossy(&fs::read(f).unwrap());
    }
    assert!(!seen.contains("SECRET"), "the key got out");

    // Removing it asks first.
    let mut rt = home.launch();
    show(&mut rt, Page::Listening);
    until(&mut rt, "the key", |s| s.ui.settings.key == KeyState::Saved);
    click(&mut rt, "key-remove");
    assert!(keys::read(&home.keys, DEEPGRAM_KEY).unwrap().is_some());
    click(&mut rt, "key-remove-yes");
    until(&mut rt, "the key removed", |s| s.ui.settings.key == KeyState::Missing);
    assert_eq!(keys::read(&home.keys, DEEPGRAM_KEY).unwrap(), None);
    quit(rt);
}

/// Every file under `dir`.
fn files(dir: std::path::PathBuf) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() { out.extend(files(e.path())) } else { out.push(e.path()) }
    }
    out
}

#[test]
fn remote_control_opens_step_by_step_and_the_network_only_with_a_code() {
    let home = Home::new();
    let mut rt = home.launch();
    show(&mut rt, Page::Remote);
    // Any free port: the usual ones may be in use on this computer.
    rt.update(|s, _| settings::set_remote(s, |r| (r.http_port, r.osc_port) = (0, 0)));
    settle(&mut rt);
    assert_eq!(rt.state.ui.data.remote_state, RemoteState::Off);
    click(&mut rt, "remote-http");
    until(&mut rt, "HTTP", |s| matches!(&s.ui.data.remote_state, RemoteState::On { http: Some(a), osc: None, token: None, .. } if a.starts_with("127.0.0.1")));

    click(&mut rt, "reach-1");
    assert!(rt.state.ui.settings.ask_network, "asked before anything opens");
    assert!(!rt.state.ui.data.remote.other_devices);
    click(&mut rt, "network-cancel");
    assert!(!rt.state.ui.data.remote.other_devices);
    click(&mut rt, "reach-1");
    click(&mut rt, "network-allow");
    let coded = |s: &AppState| match &s.ui.data.remote_state {
        RemoteState::On { token: Some(t), .. } => Some(t.expose(str::to_owned)),
        _ => None,
    };
    until(&mut rt, "a code", |s| coded(s).is_some());
    let first = coded(&rt.state).unwrap();
    assert!(!format!("{:?}", rt.state.ui.data).contains(&first), "the code never prints");

    // OSC has no code, so it stays on this computer until a device is listed.
    click(&mut rt, "remote-osc");
    let osc = |s: &AppState| match &s.ui.data.remote_state {
        RemoteState::On { osc: Some(a), .. } => a.clone(),
        _ => String::new(),
    };
    until(&mut rt, "OSC", |s| osc(s).starts_with("127.0.0.1:"));
    type_in(&mut rt, "osc-from", "192.168.1.31");
    until(&mut rt, "OSC for that device", |s| osc(s).starts_with("0.0.0.0:"));

    click(&mut rt, "code-new");
    until(&mut rt, "a new code", |s| coded(s).is_some_and(|c| c != first));
    assert_eq!(keys::read(&home.keys, REMOTE_TOKEN).unwrap(), coded(&rt.state));
    quit(rt);
}

// ---- themes ---------------------------------------------------------------------------------

fn png() -> Vec<u8> {
    rune::encode_png_rgba8(8, 4, &[200; 8 * 4 * 4]).unwrap()
}

fn own(s: &AppState) -> Vec<Theme> {
    s.services.themes.all().iter().filter(|t| !t.builtin).map(|t| (**t).clone()).collect()
}

/// A hand-placed theme on an image, saved and put on the main output.
fn make_theme(rt: &mut Runtime<AppState>, home: &Home) -> (Theme, String) {
    fs::write(home.path("sky.png"), png()).unwrap();
    let file = home.path("sky.png");
    let mut saved = None;
    rt.update(|s, _| {
        let asset = s.services.themes.add_image(&file).unwrap();
        let base = Theme::classic_dark();
        let place = |y: f32| FracRect { x: 0.1, y, w: 0.8, h: 0.3 };
        let t = Theme {
            id: String::new(),
            name: "Sky".into(),
            builtin: false,
            layout: LayoutKind::Free(FreeBoxes { text_box: place(0.1), reference: place(0.6), verse: place(0.15), second: Some(place(0.4)) }),
            background: Background::Image {
                asset: asset.clone(),
                fit: ImageFit::Contain,
                brightness: 0.5,
                tint: Some(Rgba([1, 2, 3, 4])),
                fallback: Rgba::BLACK,
            },
            ..base
        };
        let t = s.services.themes.save(&t).unwrap();
        themes::publish(s, None);
        themes::use_on_main(s, &t.id);
        saved = Some(((*t).clone(), asset));
    });
    settle(rt);
    saved.unwrap()
}

#[test]
fn themes_and_their_images_survive_a_restart() {
    let home = Home::new();
    let mut rt = home.launch();
    let (sky, asset) = make_theme(&mut rt, &home);
    let main = rt.state.core.main_theme.clone();
    assert_eq!(main.as_deref(), Some("Sky"));
    quit(rt);

    let mut rt = home.launch();
    until(&mut rt, "the image", |s| s.services.themes.image(&asset).is_some());
    assert_eq!(own(&rt.state), std::slice::from_ref(&sky), "exactly as it was saved");
    assert_eq!(rt.state.core.main_theme, main);
    // Settings can start over without touching it.
    rt.update(|s, _| data::ask(s, DataRequest::ResetProfile));
    until(&mut rt, "the reset", |s| toast(s).contains("reset"));
    assert_eq!(own(&rt.state), [sky]);
    quit(rt);
    assert_eq!(home.profile().typed::<ThemesSection>(Section::Themes).unwrap().custom.len(), 1);
}

#[test]
fn a_damaged_theme_is_reported_and_kept_as_it_is() {
    let home = Home::new();
    let mut rt = home.launch();
    make_theme(&mut rt, &home);
    quit(rt);

    // One theme from a later version, one that is nonsense, and a broken image.
    let damaged = [
        serde_json::json!({ "schema_version": 999, "id": "later", "shine": true }),
        serde_json::json!({ "id": 5, "name": "???" }),
    ];
    let OpenOutcome::Ready(mut p) = Profile::open(&home.data().join(PROFILE_FILE)) else { panic!() };
    let snap = p.read().unwrap();
    let mut t: ThemesSection = snap.typed(Section::Themes).unwrap();
    t.custom.extend(damaged.iter().map(|d| d.as_object().unwrap().clone()));
    p.write(snap.revision, vec![(Section::Themes, sections::encode(Section::Themes, &t).unwrap())]).unwrap();
    drop(p);
    let image = fs::read_dir(home.data().join(IMAGES)).unwrap().next().unwrap().unwrap().path();
    fs::write(&image, b"not an image").unwrap();

    let mut rt = home.launch();
    until(&mut rt, "the report", |s| s.ui.data.unreadable_themes == 2);
    until(&mut rt, "word of the image", |s| toast(s).contains("image"));
    assert_eq!(own(&rt.state).len(), 1);
    show(&mut rt, Page::Data);
    assert!(rt.find("unreadable-themes").is_some());
    // Saving another theme writes the list again, with the damaged ones in it.
    rt.update(|s, _| {
        let t = Theme { id: String::new(), name: "Plain".into(), builtin: false, ..Theme::classic_dark() };
        s.services.themes.save(&t).unwrap();
        themes::publish(s, None);
    });
    quit(rt);
    let kept = home.profile().typed::<ThemesSection>(Section::Themes).unwrap().custom;
    assert_eq!(kept.len(), 4);
    for d in &damaged {
        assert!(kept.contains(d.as_object().unwrap()), "unchanged");
    }
    assert_eq!(fs::read(&image).unwrap(), b"not an image", "never overwritten");
}

fn video() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rhema-output/tests/fixtures/bar.mp4")
}

/// Choose a video in the builder, as the operator does, and save the theme.
fn make_video_theme(rt: &mut Runtime<AppState>, file: &std::path::Path) -> Theme {
    rt.update(|s, _| {
        themes::create(s, false);
        s.themes.builder.as_mut().unwrap().name.text = "Sea".into();
        themes::choose_video(s, file);
    });
    until(rt, "the copy", |s| s.themes.builder.as_ref().unwrap().draft().background.asset().is_some());
    rt.update(|s, _| assert!(themes::save(s)));
    settle(rt);
    own(&rt.state).pop().unwrap()
}

fn source(t: &Theme) -> Option<&str> {
    match &t.background {
        Background::Video { source, .. } => source.as_deref(),
        _ => panic!("no video"),
    }
}

#[test]
fn a_video_theme_survives_a_restart_and_a_missing_file() {
    let home = Home::new();
    let mut rt = home.launch();
    let t = make_video_theme(&mut rt, &video());
    let asset = t.background.video().unwrap().to_owned();
    assert_eq!(source(&t), None);
    quit(rt);
    let file = home.data().join(VIDEOS).join(format!("{asset}.mp4"));
    assert_eq!(fs::read(&file).unwrap(), fs::read(video()).unwrap());

    let mut rt = home.launch();
    until(&mut rt, "the first picture", |s| s.services.themes.image(&asset).is_some());
    assert_eq!(own(&rt.state), std::slice::from_ref(&t), "exactly as it was saved");
    quit(rt);

    fs::remove_file(&file).unwrap();
    let mut rt = home.launch();
    until(&mut rt, "word of the video", |s| toast(s).contains("video is missing"));
    assert_eq!(own(&rt.state), std::slice::from_ref(&t));
    // The builder says so too, in place.
    rt.update(|s, _| {
        themes::open_gallery(s);
        themes::edit(s, &t.id);
        s.themes.builder.as_mut().unwrap().part = themes::Part::Background;
    });
    until(&mut rt, "the message in the builder", |_| true);
    for _ in 0..400 {
        if rt.find("video-problem").is_some() {
            break;
        }
        pass(&mut rt, 20);
    }
    assert!(rt.find("video-problem").is_some());
    quit(rt);
    // Put back, all is well again.
    fs::copy(video(), &file).unwrap();
    let mut rt = home.launch();
    until(&mut rt, "the first picture", |s| s.services.themes.image(&asset).is_some());
    quit(rt);
}

#[test]
fn a_video_that_cannot_be_copied_is_played_where_it_is_and_copied_later() {
    let home = Home::new();
    fs::create_dir_all(home.data()).unwrap();
    // Nothing can be written here.
    fs::write(home.data().join(VIDEOS), b"in the way").unwrap();
    let mine = home.path("mine.mp4");
    fs::copy(video(), &mine).unwrap();
    let mut rt = home.launch();
    let t = make_video_theme(&mut rt, &mine);
    assert_eq!(source(&t), mine.to_str());
    assert!(rt.state.services.themes.video(t.background.video().unwrap()) == Some(mine.clone()));
    quit(rt);

    // Still no room: still there.
    let mut rt = home.launch();
    until(&mut rt, "the first picture", |s| s.services.themes.image(t.background.video().unwrap()).is_some());
    assert_eq!(source(&own(&rt.state)[0]), mine.to_str());
    quit(rt);

    fs::remove_file(home.data().join(VIDEOS)).unwrap();
    let mut rt = home.launch();
    until(&mut rt, "the copy", |s| own(s).first().is_some_and(|t| source(t).is_none()));
    quit(rt);
    fs::remove_file(&mine).unwrap();
    let mut rt = home.launch();
    until(&mut rt, "the first picture", |s| s.services.themes.image(t.background.video().unwrap()).is_some());
    assert_eq!(source(&own(&rt.state)[0]), None);
    quit(rt);
}
