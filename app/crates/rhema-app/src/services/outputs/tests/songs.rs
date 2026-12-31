//! Songs have a theme and a place of their own on every output.

use rhema_core::{CueKey, Desk as On, Input, SongCue};
use rhema_ui::Product;

use super::*;

impl Desk {
    fn go_to(&mut self, product: Product) {
        self.update(|s| {
            s.ui.product = product;
            rhema_ui::songs::show_desk(s);
        });
    }
    fn sing(&mut self, words: &str) {
        let cue = SongCue {
            key: CueKey("s1".into()),
            item: 0,
            chip: 1,
            title: "Test song".into(),
            group: "Verse 1".into(),
            words: words.into(),
            caption: None,
            number: 1,
            total: 1,
            sung: true,
        };
        let key = cue.key.clone();
        self.go_to(Product::Songs);
        self.update(|s| {
            rhema_ui::apply(s, Input::SongRun { run: [cue].into(), preview: Some(key) });
        });
        self.act(Action::PresentPreview);
        assert!(self.rt.state.core.live_song().is_some());
    }
    fn corner(&self, name: &str) -> Option<[u8; 4]> {
        self.net.last(name).and_then(|s| s.pixels.first_chunk().copied())
    }
}

#[test]
fn a_song_uses_its_own_theme_and_a_verse_keeps_its_own() {
    let hall = OutputSpec { song_theme: theme::MODERN_LIGHT.into(), ..ndi(1, "Hall", theme::CLASSIC_DARK) };
    let mut d = desk_with(with(vec![hall]), true);
    d.on_air();
    let bright = |c: Option<[u8; 4]>| c.is_some_and(|c| c[0] > 128);
    d.act(Action::PresentPassage(john(16)));
    d.all_show_live(&["Hall"]);
    assert!(!bright(d.corner("Hall")));
    d.sing("Sing with me");
    d.until("the song's own theme", |d| bright(d.corner("Hall")));
    // Clear takes the words away and leaves the background they were on.
    d.act(Action::Clear);
    d.all_show_live(&["Hall"]);
    assert!(bright(d.corner("Hall")));
    d.act(Action::PresentPassage(john(17)));
    d.until("the verse's own theme", |d| !bright(d.corner("Hall")));
}

#[test]
fn an_output_can_be_for_songs_only_or_for_the_bible_only() {
    let see_through = |o: OutputSpec| OutputSpec { see_through: true, ..o };
    let bible = see_through(OutputSpec { songs: false, ..ndi(1, "Bible", theme::LOWER_THIRDS) });
    let songs = see_through(OutputSpec { bible: false, ..ndi(2, "Songs", theme::LOWER_THIRDS) });
    let mut d = desk_with(with(vec![bible, songs]), true);
    d.on_air();
    let empty = |d: &Desk, n: &str| d.net.last(n).is_some_and(|s| s.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
    d.act(Action::PresentPassage(john(16)));
    d.until("only the first has the verse", |d| !empty(d, "Bible") && empty(d, "Songs"));
    d.sing("Sing with me");
    d.until("each has its own", |d| !empty(d, "Bible") && !empty(d, "Songs"));
    // Clear on the Songs page takes off the song and leaves the verse, and the other way round.
    d.act(Action::Clear);
    d.until("the song is gone", |d| !empty(d, "Bible") && empty(d, "Songs"));
    d.act(Action::Restore);
    d.until("the song is back", |d| !empty(d, "Bible") && !empty(d, "Songs"));
    d.go_to(Product::Bible);
    d.act(Action::Clear);
    d.until("the verse is gone", |d| empty(d, "Bible") && !empty(d, "Songs"));
    d.act(Action::PresentPassage(john(17)));
    d.until("both again", |d| !empty(d, "Bible") && !empty(d, "Songs"));
    d.act(Action::Black);
    d.until("Black is for all", |d| !d.net.last("Songs").is_some_and(|s| s.pixels.as_chunks::<4>().0.iter().any(|p| p[..3] != [0; 3])));
    d.act(Action::Black);
    d.go_to(Product::Songs);

    // Each page looks at the output that shows its words, until the operator picks another.
    let shown = |d: &Desk| d.rt.state.outputs.monitored().map(|o| o.id);
    assert_eq!(shown(&d), Some(OutputId(2)));
    d.go_to(Product::Bible);
    assert_eq!(shown(&d), Some(OutputId(1)));
    d.update(|s| desk::set_monitor(s, OutputId(2)));
    assert_eq!(shown(&d), Some(OutputId(2)));
    d.go_to(Product::Songs);
    d.update(|s| desk::set_monitor(s, OutputId(1)));
    d.go_to(Product::Bible);
    assert_eq!(shown(&d), Some(OutputId(2)), "the Songs page's choice is its own");
}

#[test]
fn changing_one_theme_in_outputs_or_themes_leaves_the_other() {
    let mut d = desk_with(three(), true);
    let main = |d: &Desk| d.rt.state.outputs.settings.main().map(|m| (m.theme.clone(), m.theme_for(On::Songs).to_owned())).unwrap();
    d.update(|s| {
        desk::select(s, OutputId(1));
        desk::edit(s, |e| e.set_theme(On::Songs, theme::MODERN_LIGHT.into()));
        desk::save(s);
    });
    assert_eq!(main(&d), (theme::CLASSIC_DARK.into(), theme::MODERN_LIGHT.into()));
    d.act(Action::ThemeSet("Lower Thirds".into()));
    assert_eq!(main(&d), (theme::LOWER_THIRDS.into(), theme::MODERN_LIGHT.into()));
    d.update(|s| rhema_ui::themes::use_for_songs(s, theme::CLASSIC_DARK));
    assert_eq!(main(&d), (theme::LOWER_THIRDS.into(), theme::CLASSIC_DARK.into()));
    assert_eq!(rhema_ui::themes::used_by(&d.rt.state, theme::CLASSIC_DARK), ["Main (songs)"]);
    // An output needs at least one of the two.
    let off = d.rt.state.outputs.settings.main().map(|m| OutputSpec { bible: false, songs: false, ..m.clone() }).unwrap();
    assert!(d.rt.state.outputs.settings.problem(&off).is_some());
}

/// Two outputs left as they are made, for both; only the output picked on each page differs.
#[test]
fn picking_a_different_output_on_each_page_keeps_them_apart() {
    let made = |id, name| OutputSpec { see_through: true, ..ndi(id, name, theme::LOWER_THIRDS) };
    let mut d = desk_with(with(vec![made(1, "Shared"), made(2, "Bible"), made(3, "Songs")]), true);
    d.on_air();
    let empty = |d: &Desk, n: &str| d.net.last(n).is_some_and(|s| s.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
    let words = |d: &Desk, n: &str| d.net.last(n).map(|s| s.pixels.clone());
    d.go_to(Product::Bible);
    d.update(|s| desk::set_monitor(s, OutputId(2)));
    d.go_to(Product::Songs);
    d.update(|s| desk::set_monitor(s, OutputId(3)));
    d.go_to(Product::Bible);
    d.act(Action::PresentPassage(john(16)));
    d.until("the verse is not on the songs output", |d| !empty(d, "Bible") && !empty(d, "Shared") && empty(d, "Songs"));
    let verse = words(&d, "Bible");
    d.sing("Sing with me");
    d.until("the song", |d| !empty(d, "Songs") && words(d, "Shared") == words(d, "Songs"));
    assert_eq!(words(&d, "Bible"), verse, "the verse stays");
    let song = words(&d, "Songs");
    d.go_to(Product::Bible);
    d.act(Action::PresentPassage(john(17)));
    d.until("another verse", |d| words(d, "Bible") != verse);
    d.act(Action::Clear);
    d.until("no verse", |d| empty(d, "Bible"));
    assert_eq!(words(&d, "Songs"), song, "the song stays through a new verse and a Clear");
    // The same output on both pages: it is for both again.
    d.go_to(Product::Songs);
    d.update(|s| desk::set_monitor(s, OutputId(2)));
    d.act(Action::PresentPreview);
    d.until("the song is there too", |d| !empty(d, "Bible"));
}
