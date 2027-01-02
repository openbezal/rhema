//! Direct references hold still while the operator picks from them (UI-55), and the desk stays
//! aligned at its narrowest.

use super::*;

const NARROWEST: (f32, f32) = (1280.0, 800.0);

fn listed(rt: &Runtime<AppState>) -> Vec<Passage> {
    rt.state.core.feeds.direct.iter().map(|c| c.passage).collect()
}

fn key_of(rt: &Runtime<AppState>, p: Passage) -> String {
    let c = rt.state.core.feeds.direct.iter().find(|c| c.passage == p).expect("listed");
    format!("direct-{}", c.id)
}

fn hover(rt: &mut Runtime<AppState>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} not on screen"));
    rt.pointer_move(x, y);
    settle(rt);
}

fn at(size: (f32, f32)) -> Runtime<AppState> {
    let mut rt = crate::app(crate::Setup { with_demo: true, ..Default::default() }, |_| None).headless_runtime(size, Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

#[test]
fn a_new_reference_cannot_slide_under_the_pointer() {
    for size in [NARROWEST, (1512.0, 945.0)] {
        let mut rt = at(size);
        let before = listed(&rt);
        let target = key_of(&rt, before[1]);
        hover(&mut rt, &target);
        let place = rt.find(&target);
        let clear = rt.find("direct-clear");
        let auto = rt.find("auto");
        hear_direct(&mut rt, v(43, 3, 17));
        hear_direct(&mut rt, v(43, 3, 18));
        assert_eq!(listed(&rt), before);
        assert_eq!(rt.find(&target), place);
        assert_eq!((rt.find("direct-clear"), rt.find("auto")), (clear, auto), "the buttons stay put too");
        let (x, y) = place.unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.core.preview, Some(before[1]), "the click got the verse it was aimed at");

        click(&mut rt, "direct-apply");
        assert_eq!(listed(&rt)[..2], [v(43, 3, 18), v(43, 3, 17)]);
        assert!(rt.find("direct-apply").is_none());
    }
}

#[test]
fn leaving_the_list_brings_it_up_to_date() {
    let mut rt = at((1512.0, 945.0));
    let first = key_of(&rt, listed(&rt)[0]);
    hover(&mut rt, &first);
    hear_direct(&mut rt, v(43, 3, 17));
    hover(&mut rt, "product-bible");
    wait(&mut rt, 4.0);
    assert_eq!(listed(&rt)[0], v(43, 3, 17));
    assert!(!rt.state.core.feeds.direct_frozen);
}

#[test]
fn using_one_list_does_not_hold_the_other() {
    let mut rt = at((1512.0, 945.0));
    let first = key_of(&rt, listed(&rt)[0]);
    hover(&mut rt, &first);
    let feeds = &rt.state.core.feeds;
    assert!(feeds.direct_frozen && !feeds.paraphrases_frozen);
}

#[test]
fn nothing_is_cut_off_or_out_of_line_at_the_narrowest_window() {
    let mut rt = at(NARROWEST);
    let (_, top) = rt.find("listen-toggle").expect("Stop is on screen");
    // A click in the middle of the button lands, so it is inside the bar.
    click(&mut rt, "listen-toggle");
    assert!(!rt.state.core.listening, "Stop at y {top} was clickable");
    let ids: Vec<u64> = rt.state.core.queue.iter().map(|i| i.id).collect();
    let xs: Vec<f32> = ids.iter().filter_map(|id| rt.find(&format!("queue-{id}-play"))).map(|(x, _)| x).collect();
    assert!(xs.len() > 1, "queue rows are drawn");
    let clear = |key| rt.find(key).expect("on screen").0;
    assert!((clear("direct-clear") - clear("paraphrase-clear")).abs() < 0.5, "both Clear buttons share an edge");
    assert!(xs.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5), "one column of buttons: {xs:?}");
}

/// Windows draws its minimize, maximize and close over the right end of the top bar.
#[test]
fn the_top_bar_leaves_room_for_the_windows_buttons() {
    const BUTTONS: f32 = 3.0 * rune::Titlebar::CAPTION_BUTTON_WIDTH;
    for size in [NARROWEST, (1512.0, 945.0)] {
        let mut rt = at(size);
        rt.set_chrome_insets(rune::ChromeInsets::new(0.0, 0.0, 56.0));
        settle(&mut rt);
        let x = |rt: &Runtime<AppState>, key: &str| rt.find(key).unwrap_or_else(|| panic!("{key} not on screen")).0;
        let keys = ["live", "black", "clear", "new-session", "outputs", "themes", "settings"];
        let before = keys.map(|k| x(&rt, k));
        let songs = x(&rt, "product-songs");
        rt.set_chrome_insets(rune::ChromeInsets::new(0.0, BUTTONS, 56.0));
        settle(&mut rt);
        for (key, was) in keys.into_iter().zip(before) {
            assert!((was - x(&rt, key) - BUTTONS).abs() < 1.0, "{key} moves clear of the buttons whole at {}", size.0);
        }
        assert_eq!(x(&rt, "product-songs"), songs, "nothing on the left is squeezed at {}", size.0);
        assert!(x(&rt, "live") - songs > 80.0, "Songs and Live do not meet at {}", size.0);
    }
}

/// A small laptop, with the three buttons of Windows at the right.
#[test]
fn on_a_small_laptop_nothing_in_the_top_bar_overlaps() {
    const BUTTONS: f32 = 3.0 * rune::Titlebar::CAPTION_BUTTON_WIDTH;
    for w in [1008.0, 1097.0, 1198.0, 1264.0] {
        let mut rt = at((w, 672.0));
        rt.set_chrome_insets(rune::ChromeInsets::new(0.0, BUTTONS, 56.0));
        settle(&mut rt);
        let x = |key: &str| rt.find(key).unwrap_or_else(|| panic!("{key} not on screen")).0;
        let keys = ["product-songs", "live", "black", "clear", "new-session", "outputs", "themes", "settings"].map(x);
        assert!(keys.is_sorted(), "{keys:?} at {w}");
        assert!(keys[7] < w - BUTTONS - 18.0, "Settings is clear of the buttons at {w}: {}", keys[7]);
        assert!(keys[1] - keys[0] > 80.0, "Songs and Live do not meet at {w}");
    }
}

/// Off a Mac the system moves a window only by the parts of it that say so.
#[test]
fn the_window_moves_by_the_empty_part_of_the_top_bar() {
    let mut rt = at(NARROWEST);
    let (songs, y) = rt.find("product-songs").expect("Songs");
    let live = rt.find("live").expect("Live").0;
    let drag = |rt: &mut Runtime<AppState>, x: f32, y: f32| {
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30.0, y);
        let asked = rt.take_titlebar_action().is_some();
        rt.pointer_up(x + 30.0, y);
        settle(rt);
        asked
    };
    assert!(drag(&mut rt, (songs + live) / 2.0, y), "the space between Songs and Live");
    assert!(!drag(&mut rt, live, y), "a button keeps its press");
    assert!(!drag(&mut rt, (songs + live) / 2.0, 300.0), "the desk below does not move the window");
}
