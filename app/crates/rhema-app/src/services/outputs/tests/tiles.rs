//! The pictures on the Outputs screen: each tile ends on the current verse and theme, and one
//! without a picture yet says so.

use rhema_output::Fault;

use super::steps::{Room, all_three};
use super::*;

impl Room {
    /// Once everything is drawn, every tile and every output shows its part of `at`.
    fn tiles_at(&mut self, what: &str, at: (u16, u16)) {
        self.expect_at(what, at);
        assert_eq!(self.tiles(), self.wanted(at), "{what}: the tiles");
        for (o, _) in self.on() {
            assert_eq!(self.d.state(o.id.0), OutputState::Live, "{what}: {}", o.name);
        }
    }
    fn set(&mut self, id: u32, f: impl Fn(&mut OutputSpec)) {
        self.d.update(|s| {
            desk::select(s, OutputId(id));
            desk::edit(s, &f);
            desk::save(s);
            desk::answer(s, true);
        });
        let now = self.d.rt.state.outputs.settings.clone();
        for (o, _) in &mut self.outputs {
            if let Some(n) = now.get(o.id) {
                *o = n.clone();
            }
        }
        self.draw_references(id);
    }
}

#[test]
fn every_tile_ends_on_the_current_verse_and_theme() {
    let late = OutputSpec { enabled: false, ..ndi(4, "Late", theme::CLASSIC_DARK) };
    let mut r = Room::new([all_three(), vec![late]].concat());
    r.d.rt.update(|s, _| desk::open(s, None));
    r.present(5);
    r.tiles_at("the first verse", (5, 0));
    let themes = [theme::LOWER_THIRDS, theme::CLASSIC_DARK, theme::MODERN_LIGHT, "large"];
    for round in 0..12usize {
        // A verse, with nothing else after it.
        let v = 6 + (round % 7) as u16;
        r.present(v);
        r.tiles_at(&format!("round {round}: a verse"), (v, 0));
        // One output's theme only: nothing redraws the others.
        let which = 1 + (round % 3) as u32;
        r.set(which, |o| o.theme = themes[round % 4].into());
        r.tiles_at(&format!("round {round}: a theme"), (v, 0));
        // An output that joins, then nothing more happens.
        r.set(4, |o| {
            o.enabled = true;
            o.theme = themes[(round + 1) % 4].into();
        });
        r.tiles_at(&format!("round {round}: one more output"), (v, 0));
        // Size and background, then all of it at once without waiting.
        r.set(4, |o| o.size = if o.size.1 == 720 { (1920, 1080) } else { (1280, 720) });
        r.tiles_at(&format!("round {round}: a size"), (v, 0));
        r.present(9);
        r.set(which, |o| o.theme = themes[(round + 2) % 4].into());
        r.d.act(Action::VerseNext); // as remote control does: arrows are off on this screen
        let at = r.after((9, 0), true);
        r.tiles_at(&format!("round {round}: everything at once"), at);
        r.set(4, |o| o.enabled = false);
        r.tiles_at(&format!("round {round}: one less"), at);
    }
}

#[test]
fn an_output_without_a_picture_says_it_is_starting() {
    let late = OutputSpec { enabled: false, size: (1920, 1080), ..ndi(4, "Late", theme::CLASSIC_DARK) };
    let mut r = Room::new([all_three(), vec![late]].concat());
    r.d.rt.update(|s, _| desk::open(s, None));
    r.present(9);
    r.tiles_at("the others run", (9, 0));
    assert!(r.d.rt.find("output-starting-1").is_none());
    // Without a graphics card the desk itself takes most of a second to draw.
    let drawn = Instant::now();
    r.d.rt.frame(0.005);
    r.d.svc.inject(Fault::Stall(Duration::from_secs(5) + drawn.elapsed() * 20));
    r.set(4, |o| o.enabled = true);
    // Its sender is open long before its first picture is drawn.
    r.d.until("the sender is open", |d| d.svc.status().iter().any(|s| s.id == OutputId(4) && s.state == rhema_output::SinkState::Live));
    r.d.run_for(Duration::from_millis(700));
    assert_eq!(r.d.rt.state.outputs.status_line(OutputId(4)), "Starting…");
    assert!(r.d.rt.find("output-starting-4").is_some(), "the tile says so too");
    assert_eq!(r.d.state(1), OutputState::Live, "the others are not disturbed");
    r.d.until("it has its picture", |d| d.state(4) == OutputState::Live);
    r.d.rt.frame(0.005);
    assert!(r.d.rt.find("output-starting-4").is_none());
    assert!(r.d.rt.state.outputs.status_line(OutputId(4)).starts_with("Sending"));
    r.tiles_at("and then it is like the others", (9, 0));
}
