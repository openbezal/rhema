//! Outputs are kept between runs, and remote control says what they are doing.

use rhema_ui::data::DataRequest;

use super::*;
use crate::tests::home::Home;
use crate::tests::remote::{status, turn_on};

fn launch(home: &Home) -> Desk {
    let mut d = desk_from(OutputSettings::default(), true, crate::Setup { data: Some(home.config()), ..Default::default() });
    d.until("settings", |d| d.rt.state.ui.data.loaded);
    d
}

#[test]
fn outputs_come_back_after_a_restart_in_clear() {
    let home = Home::new();
    let mut d = launch(&home);
    d.update(|s| {
        for (name, theme) in [("Stream", theme::LOWER_THIRDS), ("Overflow", theme::MODERN_LIGHT)] {
            desk::add(s, OutputKind::Ndi);
            s.outputs.name.text = name.into();
            desk::edit(s, |e| {
                e.theme = theme.into();
                e.enabled = true;
                e.see_through = name == "Stream";
            });
            desk::save(s);
        }
        desk::set_monitor(s, OutputId(2));
    });
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&["Stream", "Overflow"]);
    let saved = d.rt.state.outputs.settings.clone();
    d.rt.state.services.effects.closing();
    drop(d);

    let mut d = launch(&home);
    assert_eq!(d.rt.state.outputs.settings, saved);
    d.until("both run again", |d| d.state(2) == OutputState::Live && d.state(3) == OutputState::Live);
    d.until("and send", |d| d.net.last("Stream").is_some() && d.net.last("Overflow").is_some());
    assert!(!d.rt.state.core.on_air);
    d.run_for(Duration::from_millis(300));
    for n in ["Stream", "Overflow"] {
        d.net.with(n, |f| assert!(f.shots.iter().all(Shot::is_flat), "{n}: nothing from the last service"));
    }
}

#[test]
fn outputs_that_cannot_be_read_never_stop_the_rest_from_loading() {
    let home = Home::new();
    let mut d = launch(&home);
    d.act(Action::DetectThreshold(700));
    d.rt.state.services.effects.data(DataRequest::Outputs(three()));
    d.rt.state.services.effects.closing();
    drop(d);
    let mut p = match rhema_store::Profile::open(&home.data().join(rhema_store::profile::PROFILE_FILE)) {
        rhema_store::OpenOutcome::Ready(p) => p,
        other => panic!("{other:?}"),
    };
    let snap = p.read().unwrap();
    let mut map = snap.get(rhema_store::sections::Section::Outputs).unwrap().clone();
    map["outputs"] = 7.into();
    p.write(snap.revision, vec![(rhema_store::sections::Section::Outputs, map)]).unwrap();
    p.close().unwrap();
    let d = launch(&home);
    assert_eq!(d.rt.state.core.detect_threshold, 700);
    assert_eq!(d.rt.state.outputs.settings, OutputSettings::default());
}

#[test]
fn remote_control_sees_what_every_output_is_doing() {
    let home = Home::new();
    let mut d = launch(&home);
    let (addr, _) = turn_on(&mut d.rt, false);
    d.net.with("Late", |f| f.refuse = Some("no network".into()));
    d.update(|s| {
        desk::load(s, with(vec![ndi(1, "Stream", theme::LOWER_THIRDS), ndi(2, "Late", theme::CLASSIC_DARK), OutputSpec { enabled: false, ..screen(3, "Hall") }]));
    });
    d.until("they settle", |d| d.state(1) == OutputState::Live && matches!(d.state(2), OutputState::Error(_)));
    // Nothing is pressed on the desk: the status follows the outputs by itself.
    let body = status(&mut d.rt, &addr);
    for want in [
        r#"{"fps":30,"id":"Stream","kind":"ndi","state":"on"}"#,
        r#"{"fps":30,"id":"Late","kind":"ndi","state":"error"}"#,
        r#"{"fps":null,"id":"Hall","kind":"display","state":"off"}"#,
    ] {
        assert!(body.contains(want), "{want} not in {body}");
    }
}

/// The section `outputs` as it is on disk.
fn on_disk(home: &Home) -> OutputSettings {
    let map = home.profile().get(rhema_store::sections::Section::Outputs).unwrap().clone();
    rhema_store::sections::decode(rhema_store::sections::Section::Outputs, &map).unwrap()
}

#[test]
fn an_output_picks_up_its_saved_theme_when_the_themes_arrive() {
    let home = Home::new();
    let mut d = launch(&home);
    d.update(|s| {
        desk::load(s, with(vec![ndi(1, "Main", theme::CLASSIC_DARK), OutputSpec { see_through: true, ..ndi(2, "Stream", theme::LOWER_THIRDS) }]));
    });
    let own = d.own_theme("Easter", OutputId(2));
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&["Main", "Stream"]);
    let with_own = d.net.last("Stream").unwrap().pixels;
    d.rt.state.services.effects.closing();
    drop(d);

    let mut d = launch(&home);
    assert_eq!(d.rt.state.outputs.settings.get(OutputId(2)).unwrap().theme, own.id);
    assert_eq!(rhema_ui::themes::used_by(&d.rt.state, &own.id), ["Stream (Bible)"]);
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&["Main", "Stream"]);
    assert!(d.net.last("Stream").unwrap().pixels == with_own, "the same picture as before the restart");
    d.rt.state.services.effects.closing();
    drop(d);
    assert_eq!(on_disk(&home).get(OutputId(2)).unwrap().theme, own.id);
}

#[test]
fn a_theme_that_is_missing_is_never_replaced_in_the_saved_outputs() {
    let home = Home::new();
    let mut d = launch(&home);
    d.update(|s| desk::load(s, with(vec![ndi(1, "Main", theme::CLASSIC_DARK)])));
    let own = d.own_theme("Easter", OutputId(1));
    d.rt.state.services.effects.closing();
    drop(d);
    let mut p = match rhema_store::Profile::open(&home.data().join(rhema_store::profile::PROFILE_FILE)) {
        rhema_store::OpenOutcome::Ready(p) => p,
        other => panic!("{other:?}"),
    };
    let rev = p.read().unwrap().revision;
    p.write(rev, vec![(rhema_store::sections::Section::Themes, serde_json::Map::new())]).unwrap();
    p.close().unwrap();

    let mut d = launch(&home);
    d.on_air();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&["Main"]);
    // Another change is saved without touching it.
    d.update(|s| desk::add(s, OutputKind::Ndi));
    d.rt.state.services.effects.closing();
    drop(d);
    let saved = on_disk(&home);
    assert_eq!((saved.outputs.len(), saved.main().unwrap().theme.as_str()), (2, own.id.as_str()));
}
