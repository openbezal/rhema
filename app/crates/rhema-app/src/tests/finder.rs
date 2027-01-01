//! Search everything (⌘K): found from any page, and nothing found goes on screen by itself.

use rhema_ui::finder::{Group, row_key};
use rhema_ui::settings::Section;
use rhema_ui::{AppState, Product};
use rune::{Key, Runtime};

use super::home::{Home, until};
use super::{click, press, settle, text_key, v};

fn open(rt: &mut Runtime<AppState>) {
    press(rt, Key::Command('k'), false);
    assert!(rt.state.ui.finder.is_some());
}

/// Types into it as it stands.
fn find(rt: &mut Runtime<AppState>, words: &str) {
    rt.update(|s, _| s.ui.finder.as_mut().expect("open").edit = rune::TextEdit::new(words));
    settle(rt);
}

fn titles(rt: &Runtime<AppState>) -> Vec<(Group, String)> {
    rt.state.ui.finder.as_ref().expect("open").found.iter().map(|f| (f.group, f.title.clone())).collect()
}

fn first(rt: &Runtime<AppState>) -> String {
    titles(rt).first().map(|(_, t)| t.clone()).unwrap_or_default()
}

#[test]
fn a_verse_goes_to_preview_and_never_on_screen() {
    let mut rt = super::desk(true);
    rt.update(|s, _| s.ui.one_click_live = true);
    let live = rt.state.core.live.clone();
    open(&mut rt);
    find(&mut rt, "john 3 16");
    assert_eq!(first(&rt), "John 3:16");
    press(&mut rt, Key::Enter, false);
    assert!(rt.state.ui.finder.is_none());
    assert_eq!(rt.state.core.preview, Some(v(43, 3, 16)));
    assert_eq!(rt.state.core.live, live);
    // The keys drive the desk again.
    press(&mut rt, Key::Enter, false);
    assert_eq!(rt.state.core.live_passage(), Some(v(43, 3, 16)));
}

#[test]
fn typing_and_keys_stay_in_it() {
    let mut rt = super::desk(true);
    let (live, on_air, preview) = (rt.state.core.live.clone(), rt.state.core.on_air, rt.state.core.preview);
    open(&mut rt);
    for key in ["l", "b", "c", " ", "q"] {
        text_key(&mut rt, key);
    }
    assert_eq!(rt.state.ui.finder.as_ref().unwrap().edit.text, "lbc q");
    assert_eq!(titles(&rt), []);
    press(&mut rt, Key::Enter, false);
    press(&mut rt, Key::Down, false);
    press(&mut rt, Key::Right, false);
    assert!(rt.state.ui.finder.is_some(), "nothing found, nothing done");
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.ui.finder.is_none());
    assert_eq!((&rt.state.core.live, rt.state.core.on_air, rt.state.core.black, rt.state.core.preview), (&live, on_air, false, preview));
}

#[test]
fn actions_are_found_by_name_and_by_other_words() {
    let mut rt = super::desk(true);
    for (words, name) in [("easyw", "Import songs"), ("stop li", "Stop listening"), ("blank", "Black"), ("keyboard", "Keyboard shortcuts")] {
        open(&mut rt);
        find(&mut rt, words);
        assert!(titles(&rt).contains(&(Group::Actions, name.into())), "{words}: {:?}", titles(&rt));
        press(&mut rt, Key::Escape, false);
    }
    open(&mut rt);
    find(&mut rt, "black");
    assert_eq!(first(&rt), "Black");
    press(&mut rt, Key::Enter, false);
    assert!(rt.state.core.black);
    open(&mut rt);
    find(&mut rt, "black");
    assert_eq!(first(&rt), "Turn Black off", "it says what it will do");
}

#[test]
fn every_page_opens_from_every_other_by_its_first_letter() {
    let mut rt = super::desk(true);
    let at = |rt: &Runtime<AppState>| {
        let s = &rt.state;
        if s.ui.settings.is_open() { "settings" } else if s.outputs.open { "outputs" } else if s.themes.is_open() { "themes" } else if s.ui.product == Product::Songs { "songs" } else { "bible" }
    };
    let words = [("o", "outputs"), ("t", "themes"), ("b", "bible"), ("s", "songs"), ("sett", "settings"), ("open themes", "themes"), ("go to outputs", "outputs"), ("projector", "outputs")];
    for (_, from) in words {
        for (typed, to) in words {
            for (typed, to) in [(from, from), (typed, to)] {
                if at(&rt) == to {
                    continue;
                }
                open(&mut rt);
                find(&mut rt, typed);
                assert_eq!(titles(&rt).first().map(|(g, t)| (*g, t.to_lowercase())), Some((Group::Pages, to.into())), "{typed:?} on {}", at(&rt));
                press(&mut rt, Key::Enter, false);
                assert_eq!(at(&rt), to, "{typed:?}");
            }
        }
    }
}

#[test]
fn settings_open_at_the_right_page_from_anywhere() {
    let mut rt = super::desk(true);
    rt.update(|s, _| rhema_ui::themes::open_gallery(s));
    settle(&mut rt);
    open(&mut rt);
    find(&mut rt, "deepgram");
    assert_eq!(titles(&rt), [(Group::Settings, "Listening".into())]);
    press(&mut rt, Key::Enter, false);
    assert_eq!(rt.state.ui.settings.open, Some(Section::Listening));
    assert!(!rt.state.themes.is_open());
    // And from Settings back to a page.
    open(&mut rt);
    find(&mut rt, "go to bible");
    press(&mut rt, Key::Enter, false);
    assert_eq!((rt.state.ui.settings.open, rt.state.ui.product), (None, Product::Bible));
}

#[test]
fn a_theme_being_edited_is_not_lost() {
    let mut rt = super::desk(true);
    rt.update(|s, _| {
        rhema_ui::themes::create(s, false);
        s.themes.builder.as_mut().unwrap().edit("name", |t| t.name = "Mine".into());
    });
    settle(&mut rt);
    open(&mut rt);
    find(&mut rt, "quick text");
    press(&mut rt, Key::Enter, false);
    assert!(rt.state.themes.ask.is_some() && rt.state.themes.builder.is_some());
    // The question comes first now.
    press(&mut rt, Key::Command('k'), false);
    assert!(rt.state.ui.finder.is_none());
}

#[test]
fn the_arrows_choose_and_the_mouse_does_too() {
    let mut rt = super::desk(true);
    click(&mut rt, "finder-open");
    let n = titles(&rt).len();
    assert!(n > 15, "everything it can do is listed: {n}");
    press(&mut rt, Key::Up, false);
    assert_eq!(rt.state.ui.finder.as_ref().unwrap().at, n - 1);
    press(&mut rt, Key::Down, false);
    press(&mut rt, Key::Down, false);
    assert_eq!(rt.state.ui.finder.as_ref().unwrap().at, 1);
    press(&mut rt, Key::Up, false);
    assert!(!titles(&rt).contains(&(Group::Pages, "Bible".into())), "it is there already");
    click(&mut rt, &row_key(0));
    assert_eq!(rt.state.ui.product, Product::Songs);
    click(&mut rt, "finder-open");
    click(&mut rt, "live");
    assert!(rt.state.ui.finder.is_some(), "LIVE is at hand while it is open");
}

#[test]
fn a_song_is_found_by_its_words_and_opened() {
    let home = Home::new();
    let mut rt = home.launch();
    until(&mut rt, "songs", |s| s.songs.loaded);
    click(&mut rt, "product-songs");
    super::songs::add_song(&mut rt, "Boats at Dawn", "Harbour lights are burning\nRow for the shore");
    super::songs::add_song(&mut rt, "Hills of Light", "Morning on the mountain");
    rt.update(|s, _| s.ui.product = Product::Bible);
    settle(&mut rt);
    for words in ["boats", "burning row"] {
        open(&mut rt);
        find(&mut rt, words);
        assert!(titles(&rt).contains(&(Group::Songs, "Boats at Dawn".into())), "{words}: {:?}", titles(&rt));
        press(&mut rt, Key::Escape, false);
    }
    open(&mut rt);
    find(&mut rt, "boats at");
    press(&mut rt, Key::Enter, false);
    assert_eq!(rt.state.ui.product, Product::Songs);
    until(&mut rt, "the song", |s| s.songs.open.as_ref().is_some_and(|o| o.stored.song.title == "Boats at Dawn"));
    assert!(rt.state.core.live_song().is_none());
}
