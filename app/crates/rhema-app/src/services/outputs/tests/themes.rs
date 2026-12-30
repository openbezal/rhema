//! Saved themes and the outputs that use them.

use rhema_program::Theme;
use rhema_ui::themes;

use super::*;

impl Desk {
    /// Save a copy of Lower Thirds in the operator's own themes and give it to an output.
    fn own_theme(&mut self, name: &str, output: OutputId) -> Arc<Theme> {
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
    assert_eq!(themes::used_by(&d.rt.state, &own.id), ["Stream"]);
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
    assert_eq!(themes::used_by(&d.rt.state, theme::CLASSIC_DARK), ["Main", "Stream"]);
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
    assert_eq!(themes::used_by(&d.rt.state, theme::LOWER_THIRDS), ["Main", "Stream"]);
}
