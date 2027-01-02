//! Headless desk tests: real views, layout and input routing on Rune's `Runtime`.

use rhema_core::{CardIn, Input, LiveContent, Passage, PassageRef, Score};
use rhema_ui::AppState;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

mod finder;
mod holding;
mod keyboard;
pub(crate) mod home;
mod import;
mod listening;
mod paraphrases;
mod recovery;
pub(crate) mod remote;
mod saving;
mod settings;
mod setup;
mod shortcuts;
mod songs;
mod themes;
mod translations;
mod updates;

fn v(book: u8, chapter: u16, verse: u16) -> Passage {
    Passage::verse(PassageRef::new(book, chapter, verse).unwrap())
}

fn desk(with_demo: bool) -> Runtime<AppState> {
    let mut rt = super::app(crate::Setup { with_demo, ..Default::default() }, |_| None).headless_runtime((1512.0, 945.0), Env::new(true, 1.0));
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<AppState>) {
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut Runtime<AppState>, key: Key, shift: bool) {
    rt.key(KeyEvent {
        key,
        mods: Mods {
            shift,
            ..Mods::NONE
        },
    });
    settle(rt);
}

/// Let `secs` pass on the app clock, in steps a real window would draw at most.
fn wait(rt: &mut Runtime<AppState>, secs: f64) {
    let mut left = secs;
    while left > 0.0 {
        rt.frame(left.min(0.1));
        left -= 0.1;
    }
}

/// A service event, applied as the detector will apply it.
fn feed(rt: &mut Runtime<AppState>, input: Input) {
    rt.update(|s, _| {
        rhema_ui::apply(s, input);
    });
    settle(rt);
}

fn card(passage: Passage) -> CardIn {
    CardIn { passage, score: Score::Confidence(800), heard: None, reason: None }
}

fn hear_direct(rt: &mut Runtime<AppState>, p: Passage) {
    let session = rt.state.core.session;
    feed(rt, Input::DirectCard { card: card(p), session });
}

fn hear_paraphrases(rt: &mut Runtime<AppState>, ps: &[Passage]) {
    let session = rt.state.core.session;
    feed(rt, Input::Paraphrases { batch: ps.iter().copied().map(card).collect(), session });
}

fn text_key(rt: &mut Runtime<AppState>, t: &str) {
    press(rt, Key::Text(t.into()), false);
}

fn click(rt: &mut Runtime<AppState>, key: &str) {
    rt.click(key);
    settle(rt);
}

fn double_click(rt: &mut Runtime<AppState>, key: &str) {
    let (x, y) = rt
        .find(key)
        .unwrap_or_else(|| panic!("{key} not on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.05);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn clicking_a_verse_stages_it_without_touching_live() {
    let mut rt = desk(false);
    let before = rt.state.core.live.clone();
    click(&mut rt, "verse-1-1-3");
    assert_eq!(rt.state.core.preview, Some(v(1, 1, 3)));
    assert_eq!(
        rt.state.core.live, before,
        "a click never changes Live (UI-10)"
    );
}

#[test]
fn double_click_presents_and_preview_follows() {
    let mut rt = desk(false);
    double_click(&mut rt, "verse-1-1-5");
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 5)));
    assert_eq!(rt.state.core.preview, Some(v(1, 1, 5)), "UI-13");
}

#[test]
fn the_play_button_on_a_verse_puts_it_on_screen_and_moves_nothing() {
    let mut rt = desk(false);
    let (key, next) = ("verse-1-1-2", "verse-1-1-3");
    let before = (rt.find(key), rt.find(next));
    let (x, y) = before.0.unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!((rt.find(key), rt.find(next)), before, "the words stay where they are");
    click(&mut rt, "verse-1-1-2-present");
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 2)));
    click(&mut rt, "verse-1-1-2-queue");
    assert!(rt.state.core.queue.iter().any(|q| q.passage == v(1, 1, 2)));
    assert_eq!((rt.find(key), rt.find(next)).1, before.1, "nor when it is queued");
}

#[test]
fn clicking_a_detection_stages_it_and_present_puts_it_live() {
    let mut rt = desk(true);
    let id = rt.state.core.feeds.direct[1].id; // John 3:16
    click(&mut rt, &format!("direct-{id}"));
    assert_eq!(rt.state.core.preview, Some(v(43, 3, 16)));
    assert_eq!(
        rt.state.core.live_passage(),
        Some(v(1, 1, 9)),
        "still Genesis 1:9 on screen"
    );
    let newest = rt.state.core.feeds.direct[0].id;
    click(&mut rt, &format!("direct-{newest}-present"));
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 9)));
    click(&mut rt, &format!("direct-{id}"));
    double_click(&mut rt, &format!("direct-{id}"));
    assert_eq!(rt.state.core.live_passage(), Some(v(43, 3, 16)));
}

#[test]
fn enter_and_show_on_screen_present_preview() {
    let mut rt = desk(true);
    assert_eq!(rt.state.core.preview, Some(v(1, 1, 10)));
    press(&mut rt, Key::Enter, false);
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 10)));

    click(&mut rt, "verse-1-1-12");
    click(&mut rt, "show-on-screen");
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 12)));
}

#[test]
fn number_keys_present_the_nth_detection() {
    let mut rt = desk(true);
    text_key(&mut rt, "2");
    assert_eq!(
        rt.state.core.live_passage(),
        Some(v(43, 3, 16)),
        "2nd direct reference"
    );
    press(&mut rt, Key::Text("@".into()), true);
    assert_eq!(
        rt.state.core.live_passage(),
        Some(v(45, 8, 28)),
        "⇧2 = 2nd paraphrase"
    );
    text_key(&mut rt, "9");
    assert_eq!(
        rt.state.core.live_passage(),
        Some(v(45, 8, 28)),
        "no 9th item: nothing changes"
    );
}

#[test]
fn an_emptied_bible_search_brings_the_chapter_back() {
    let mut rt = desk(true);
    let search = |rt: &mut Runtime<AppState>| {
        rt.click(rhema_ui::keymap::SEARCH_KEY);
        settle(rt);
        for c in "waters".chars() {
            text_key(rt, &c.to_string());
        }
        press(rt, Key::Enter, false);
        assert!(rt.state.ui.results.is_some());
    };
    search(&mut rt);
    click(&mut rt, "bible-search-clear");
    assert!(rt.state.ui.results.is_none() && rt.state.ui.search.text.is_empty());
    assert!(rt.find("bible-search-clear").is_none(), "nothing left to clear");
    // Deleting the words does the same.
    search(&mut rt);
    rt.click(rhema_ui::keymap::SEARCH_KEY);
    settle(&mut rt);
    for _ in 0.."waters".len() {
        assert!(rt.state.ui.results.is_some());
        press(&mut rt, Key::Backspace, false);
    }
    assert!(rt.state.ui.results.is_none());
    assert!(rt.state.core.live_passage().is_some());
}

#[test]
fn escape_layers_field_then_screen() {
    let mut rt = desk(true);
    // Field focused with text: Esc clears the text, keeps Live.
    rt.click(rhema_ui::keymap::SEARCH_KEY);
    settle(&mut rt);
    for c in ["j", "o", "h", "n"] {
        text_key(&mut rt, c);
    }
    assert_eq!(rt.state.ui.search.text, "john");
    assert!(
        rt.state.core.live_passage().is_some(),
        "typing never fires single-key verbs"
    );
    press(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.ui.search.text, "");
    assert!(rt.state.core.live_passage().is_some());
    // Empty focused field: Esc leaves the field.
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.core.live_passage().is_some());
    // Nothing else to close: Esc clears the screen.
    press(&mut rt, Key::Escape, false);
    assert!(matches!(
        rt.state.core.live.content,
        LiveContent::Cleared(_)
    ));
}

#[test]
fn escape_closes_a_dialog_before_clearing() {
    let mut rt = desk(true);
    rt.state.ui.help_open = true;
    settle(&mut rt);
    press(&mut rt, Key::Escape, false);
    assert!(!rt.state.ui.help_open);
    assert!(rt.state.core.live_passage().is_some());
}

#[test]
fn clear_and_black_buttons_dispatch() {
    let mut rt = desk(true);
    click(&mut rt, "black");
    assert!(rt.state.core.black);
    click(&mut rt, "black");
    assert!(!rt.state.core.black, "Black is a toggle (UI-30)");
    click(&mut rt, "clear");
    assert!(matches!(
        rt.state.core.live.content,
        LiveContent::Cleared(_)
    ));
    assert!(rt.state.core.on_air, "Clear keeps the outputs on air");
}

#[test]
fn a_verse_comes_back_after_black_and_clear() {
    let mut rt = desk(true);
    for cover in ["black", "clear"] {
        click(&mut rt, cover);
        click(&mut rt, "show-on-screen");
        assert!(!rt.state.core.black, "{cover}");
        assert!(rt.state.core.live_passage().is_some(), "{cover}");
    }
    let shown = rt.state.core.live_passage();
    click(&mut rt, "clear");
    assert_eq!(rt.state.core.live_passage(), None);
    click(&mut rt, "clear");
    assert_eq!(rt.state.core.live_passage(), shown, "the lit Clear button undoes it (UI-30)");
}

#[test]
fn keyboard_live_black_clear() {
    let mut rt = desk(true);
    text_key(&mut rt, "b");
    assert!(rt.state.core.black);
    text_key(&mut rt, "b");
    text_key(&mut rt, "l");
    assert!(!rt.state.core.on_air);
    text_key(&mut rt, "c");
    assert!(matches!(
        rt.state.core.live.content,
        LiveContent::Cleared(_)
    ));
}

#[test]
fn going_live_with_nothing_connected_asks_first() {
    let mut rt = desk(false);
    click(&mut rt, "live");
    assert!(!rt.state.core.on_air);
    assert!(
        rt.state.ui.confirm.is_some(),
        "NeedsConfirm shows a dialog (UI-29)"
    );
    click(&mut rt, "confirm-cancel");
    assert!(rt.state.ui.confirm.is_none() && !rt.state.core.on_air);
    click(&mut rt, "live");
    click(&mut rt, "confirm-ok");
    assert!(rt.state.core.on_air);
}

#[test]
fn arrows_and_space_step_preview_and_live() {
    let mut rt = desk(true);
    press(&mut rt, Key::Down, false);
    assert_eq!(rt.state.core.preview, Some(v(1, 1, 11)));
    assert_eq!(
        rt.state.core.live_passage(),
        Some(v(1, 1, 9)),
        "↓ moves Preview only"
    );
    text_key(&mut rt, " ");
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 10)));
    press(&mut rt, Key::Left, false);
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 9)));
}

#[test]
fn queue_play_presents_and_q_queues_preview() {
    let mut rt = desk(true);
    let before = rt.state.core.queue.len();
    click(&mut rt, "verse-1-1-8");
    text_key(&mut rt, "q");
    assert_eq!(rt.state.core.queue.len(), before + 1);
    assert_eq!(rt.state.core.queue.last().unwrap().passage, v(1, 1, 8));
    let first = rt.state.core.queue[0].clone();
    click(&mut rt, &format!("queue-{}-play", first.id));
    assert_eq!(rt.state.core.live_passage(), Some(first.passage));
    assert!(
        rt.find(&rhema_ui::verse_key(first.passage.first()))
            .is_some(),
        "the Bible list follows to the verse"
    );
}

#[test]
fn typing_a_reference_stages_it() {
    let mut rt = desk(false);
    rt.click(rhema_ui::keymap::SEARCH_KEY);
    settle(&mut rt);
    for c in "rom 8:28".chars() {
        text_key(&mut rt, &c.to_string());
    }
    press(&mut rt, Key::Enter, false);
    assert_eq!(rt.state.core.preview, Some(v(45, 8, 28)));
    assert_eq!(rt.state.core.live_passage(), None);
}

#[test]
fn product_switch_never_changes_live() {
    let mut rt = desk(true);
    let live = rt.state.core.live.clone();
    click(&mut rt, "product-songs");
    assert_eq!(rt.state.ui.product, rhema_ui::Product::Songs);
    assert!(rt.find("songs").is_some());
    assert_eq!(rt.state.core.live, live);
    click(&mut rt, "product-bible");
    assert!(rt.find("bible").is_some());
    assert_eq!(rt.state.core.live, live);
}
