//! Saved themes and the outputs that use them.

use rhema_program::Theme;
use rhema_ui::themes;

use super::*;

impl Desk {
    /// Save a copy of Lower Thirds in the operator's own themes and give it to an output.
    pub(super) fn own_theme(&mut self, name: &str, output: OutputId) -> Arc<Theme> {
        let mut kept = None;
        self.update(|s| {
            let t = Theme { id: String::new(), name: name.into(), builtin: false, ..Theme::lower_thirds() };
            kept = Some(s.services.themes.save(&t).unwrap());
            themes::publish(s, None);
            desk::select(s, output);
            desk::edit(s, |e| e.theme.clone_from(&kept.as_ref().unwrap().id));
            desk::save(s);
        });
        kept.unwrap()
    }
    /// The different pictures a feed was sent since shot `from`.
    fn pictures(&self, name: &str, from: usize) -> Vec<Arc<[u8]>> {
        self.net.with(name, |f| {
            let mut all: Vec<Arc<[u8]>> = f.shots[from..].iter().map(|s| s.pixels.clone()).collect();
            all.dedup_by(|a, b| Arc::ptr_eq(a, b));
            all
        })
    }
}

#[test]
fn saving_or_deleting_a_theme_redraws_only_the_outputs_that_use_it_once() {
    let mut d = desk_with(three(), true);
    d.on_air();
    let mut own = (*d.own_theme("Easter", OutputId(2))).clone();
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&NAMES);
    assert_eq!(themes::used_by(&d.rt.state, &own.id), ["Stream (Bible)"]);
    assert_eq!(themes::used_by(&d.rt.state, theme::CLASSIC_DARK), ["Main"]);
    assert_eq!(themes::used_by(&d.rt.state, theme::MODERN_LIGHT), ["Overflow"]);
    d.until("all is drawn", |d| d.svc.wait_idle(Duration::ZERO) && d.rt.state.outputs.control.as_ref().unwrap().is_settled());
    d.run_for(Duration::from_millis(200));

    let count = |d: &Desk| NAMES.map(|n| d.net.with(n, |f| f.shots.len() - 1));
    let from = count(&d);
    own.primary.color = rhema_program::Rgba::rgb(0xffd166);
    d.update(|s| {
        s.services.themes.save(&own).unwrap();
        themes::publish(s, None);
    });
    d.until("the new colours are sent", |d| d.pictures("Stream", from[1]).len() > 1);
    d.run_for(Duration::from_millis(300));
    assert_eq!([0, 1, 2].map(|i| d.pictures(NAMES[i], from[i]).len()), [1, 2, 1]);

    // Deleted: its outputs move to another theme in one step, with no plain theme in between.
    let from = count(&d);
    d.update(|s| {
        s.services.themes.remove(&own.id).unwrap();
        themes::publish(s, Some((own.id.clone(), theme::CLASSIC_DARK.into())));
    });
    assert_eq!(d.rt.state.outputs.settings.get(OutputId(2)).unwrap().theme, theme::CLASSIC_DARK);
    d.until("the other theme is sent", |d| d.pictures("Stream", from[1]).len() > 1);
    d.run_for(Duration::from_millis(300));
    assert_eq!([0, 1, 2].map(|i| d.pictures(NAMES[i], from[i]).len()), [1, 2, 1]);
    assert_eq!(d.rt.state.outputs.problem, None);
    assert_eq!(themes::used_by(&d.rt.state, theme::CLASSIC_DARK), ["Main", "Stream (Bible)"]);
}

#[test]
fn the_main_outputs_theme_is_the_same_everywhere() {
    let mut d = desk_with(three(), true);
    d.act(Action::ThemeSet("Modern Light".into()));
    assert_eq!(d.rt.state.outputs.settings.main().unwrap().theme, theme::MODERN_LIGHT);
    d.update(|s| {
        desk::select(s, OutputId(1));
        desk::edit(s, |e| e.theme = theme::LOWER_THIRDS.into());
        desk::save(s);
    });
    assert_eq!(d.rt.state.core.main_theme.as_deref(), Some("Lower Thirds"));
    assert_eq!(themes::main_theme_id(&d.rt.state), theme::LOWER_THIRDS);
    assert_eq!(themes::used_by(&d.rt.state, theme::LOWER_THIRDS), ["Main (Bible)", "Stream"]);
}

#[test]
fn clear_leaves_what_the_operator_chose_on_every_output() {
    use rhema_core::ClearMode;
    let outputs = vec![ndi(1, "Hall", theme::MODERN_LIGHT), OutputSpec { see_through: true, ..ndi(2, "Stream", theme::LOWER_THIRDS) }];
    let mut d = desk_with(with(outputs), true);
    d.on_air();
    let all = |d: &Desk, n: &str, want: fn(&[u8; 4]) -> bool| d.net.last(n).unwrap().pixels.as_chunks::<4>().0.iter().all(want);
    let black = |p: &[u8; 4]| *p == [0, 0, 0, 255];
    let clear = |p: &[u8; 4]| p[3] == 0;
    let bright = |p: &[u8; 4]| p[3] == 255 && p[0] > 128;
    for mode in [ClearMode::Transparent, ClearMode::Background, ClearMode::Black] {
        d.act(Action::PresentPassage(john(16)));
        d.all_show_live(&["Hall", "Stream"]);
        d.act(Action::ClearModeSet(mode));
        d.act(Action::Clear);
        d.all_show_live(&["Hall", "Stream"]);
        let (hall, stream) = match mode {
            ClearMode::Black => (all(&d, "Hall", black), all(&d, "Stream", black)),
            ClearMode::Transparent => (all(&d, "Hall", bright), all(&d, "Stream", clear)),
            ClearMode::Background => (all(&d, "Hall", bright), d.net.last("Stream").unwrap().is_flat()),
        };
        assert!(hall && stream, "{mode:?}: {hall} {stream}");
    }
}

/// A copy of Lower Thirds with `file` behind it, on output 1.
fn with_video(d: &mut Desk, file: &std::path::Path) -> String {
    let mut asset = String::new();
    let own = d.own_theme("Sea", OutputId(1));
    d.update(|s| {
        let v = s.services.themes.add_video(file)().unwrap();
        asset.clone_from(&v.asset);
        let mut t = (*own).clone();
        t.background = theme::Background::Video { asset: v.asset, fit: theme::ImageFit::Cover, brightness: 1.0, tint: None, fallback: rhema_program::Rgba::BLACK, source: None };
        s.services.themes.save(&t).unwrap();
        themes::publish(s, None);
    });
    asset
}

fn clip() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rhema-output/tests/fixtures/bar.mp4")
}

#[test]
fn a_video_plays_only_while_something_shows_it() {
    let videos = rhema_output::Videos::default();
    // A display that is off: only its tile on the desk shows the theme.
    let mut settings = with(vec![ndi(1, "Hall", theme::MODERN_LIGHT)]);
    settings.outputs[0].enabled = false;
    let mut d = desk_from(settings, true, crate::Setup { videos: videos.clone(), ..Default::default() });
    with_video(&mut d, &clip());
    let playing = |d: &mut Desk| {
        d.run_for(Duration::from_millis(400));
        let before = videos.decoded();
        d.run_for(Duration::from_millis(600));
        videos.decoded() - before
    };
    // With the Themes screen over the desk nothing shows it, and nothing decodes.
    d.update(themes::open_gallery);
    // A slow computer may still be busy with the pictures it was asked for.
    assert!((0..20).any(|_| playing(&mut d) == 0), "it never stops");
    // The builder's canvas does.
    let sea = d.rt.state.services.themes.all().iter().find(|t| t.name == "Sea").unwrap().id.clone();
    d.update(|s| themes::edit(s, &sea));
    d.until("the canvas plays", |_| videos.decoded() > 0);
    assert!(playing(&mut d) > 3);
    assert_eq!(videos.open_files(), 1);
    d.update(themes::open_gallery);
    d.update(|s| s.outputs.settings.outputs[0].enabled = false);
    assert!((0..20).any(|_| playing(&mut d) == 0), "it never stops");
}

#[test]
fn a_lost_video_is_told_on_the_desk_in_plain_words() {
    let videos = rhema_output::Videos::default();
    let mut d = desk_from(with(vec![ndi(1, "Hall", theme::MODERN_LIGHT)]), true, crate::Setup { videos: videos.clone(), ..Default::default() });
    d.on_air();
    let asset = with_video(&mut d, &clip());
    d.act(Action::PresentPassage(john(16)));
    d.until("the video plays", |_| videos.open_files() == 1);
    assert_eq!(d.rt.state.outputs.problem, None);
    let file = d.rt.state.services.themes.video(&asset).unwrap();
    // Everything stops using it, then the file goes.
    let sea = d.rt.state.services.themes.all().iter().find(|t| t.name == "Sea").unwrap().id.clone();
    d.act(Action::ThemeSet("Modern Light".into()));
    d.until("nothing uses the video", |_| videos.open_files() == 0);
    std::fs::remove_file(file).unwrap();
    d.update(|s| themes::use_on_main(s, &sea));
    d.until("the message", |d| d.rt.state.outputs.problem.as_ref().is_some_and(|p| p.starts_with("Sea: ")));
    d.act(Action::PresentPassage(john(17)));
    d.all_show_live(&["Hall"]);
}
