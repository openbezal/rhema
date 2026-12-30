//! The Paraphrases list holds still while the operator picks from it (UI-59–62, UI-66).

use rhema_core::CardKind;

use super::*;

fn listed(rt: &Runtime<AppState>) -> Vec<Passage> {
    rt.state.core.feeds.paraphrases.iter().map(|c| c.passage).collect()
}

/// The screen key of the card for `p`.
fn key_of(rt: &Runtime<AppState>, p: Passage) -> String {
    let c = rt.state.core.feeds.paraphrases.iter().find(|c| c.passage == p).expect("listed");
    format!("paraphrase-{}", c.id)
}

fn hover(rt: &mut Runtime<AppState>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} not on screen"));
    rt.pointer_move(x, y);
    settle(rt);
}

/// Move the pointer to the Bible header, far from the detection lists.
fn leave(rt: &mut Runtime<AppState>) {
    let (x, y) = rt.find("product-bible").expect("top bar");
    rt.pointer_move(x, y);
    settle(rt);
}

#[test]
fn a_new_batch_never_reorders_cards_already_shown() {
    let mut rt = desk(true);
    let before = listed(&rt);
    assert_eq!(before, [v(19, 23, 1), v(45, 8, 28), v(62, 4, 9)]);
    // Ranked the other way round, with one new verse.
    hear_paraphrases(&mut rt, &[v(62, 4, 9), v(43, 3, 17), v(45, 8, 28)]);
    let after = listed(&rt);
    assert_eq!(after[0], v(43, 3, 17));
    assert_eq!(after[1..], before[..]);
    let ys: Vec<f32> = after.iter().map(|p| rt.find(&key_of(&rt, *p)).expect("on screen").1).collect();
    assert!(ys.is_sorted(), "drawn top to bottom in that order: {ys:?}");
}

#[test]
fn hovering_holds_every_card_in_place_and_leaving_releases_after_a_pause() {
    let mut rt = desk(true);
    let before = listed(&rt);
    let target = key_of(&rt, v(45, 8, 28));
    hover(&mut rt, &target);
    assert!(rt.state.core.feeds.paraphrases_frozen);
    let place = rt.find(&target);

    hear_paraphrases(&mut rt, &[v(43, 3, 17)]);
    hear_paraphrases(&mut rt, &[v(43, 3, 18), v(62, 4, 9)]);
    wait(&mut rt, 5.0);
    assert_eq!(listed(&rt), before);
    assert_eq!(rt.find(&target), place, "the card under the pointer did not move");
    let (x, y) = place.unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.core.preview, Some(v(45, 8, 28)), "the click got the verse being read");

    leave(&mut rt);
    wait(&mut rt, 1.3);
    assert_eq!(listed(&rt), before, "still held just after leaving");
    wait(&mut rt, 0.3);
    assert!(!rt.state.core.feeds.paraphrases_frozen);
    assert_eq!(listed(&rt)[..2], [v(43, 3, 18), v(43, 3, 17)]);
    assert_eq!(listed(&rt)[2..], before[..]);
}

#[test]
fn coming_back_before_the_pause_ends_keeps_the_list_held() {
    let mut rt = desk(true);
    let target = key_of(&rt, v(45, 8, 28));
    hover(&mut rt, &target);
    leave(&mut rt);
    wait(&mut rt, 1.0);
    hover(&mut rt, &target);
    wait(&mut rt, 3.0);
    assert!(rt.state.core.feeds.paraphrases_frozen);
}

#[test]
fn keyboard_focus_inside_the_section_holds_the_list() {
    let mut rt = desk(true);
    let target = key_of(&rt, v(19, 23, 1));
    rt.update(move |_, tx| tx.focus(format!("{target}-present"), true));
    settle(&mut rt);
    wait(&mut rt, 3.0);
    assert!(rt.state.core.feeds.paraphrases_frozen);
    rt.update(|_, tx| tx.blur());
    settle(&mut rt);
    wait(&mut rt, 1.6);
    assert!(!rt.state.core.feeds.paraphrases_frozen);
}

#[test]
fn scrolling_the_list_holds_it() {
    let mut rt = desk(true);
    let batch: Vec<Passage> = (1..=12).map(|n| v(1, 1, n)).collect();
    hear_paraphrases(&mut rt, &batch);
    let (x, y) = rt.find("paraphrase-list").expect("list");
    // A wheel turn with no pointer move first: only the scroll itself reports.
    rt.wheel(x, y, -120.0);
    settle(&mut rt);
    assert!(rt.state.core.feeds.paraphrases_frozen);
}

#[test]
fn leaving_the_bible_desk_releases_the_list() {
    let mut rt = desk(true);
    let target = key_of(&rt, v(45, 8, 28));
    hover(&mut rt, &target);
    rt.update(|s, _| s.ui.product = rhema_ui::Product::Songs);
    wait(&mut rt, 2.0);
    assert!(!rt.state.core.feeds.paraphrases_frozen);
}

#[test]
fn the_updates_pill_counts_new_verses_and_applies_them_on_click() {
    let mut rt = desk(true);
    assert!(rt.find("paraphrase-apply").is_none(), "no pill with nothing waiting");
    let target = key_of(&rt, v(45, 8, 28));
    hover(&mut rt, &target);
    // Romans 8:28 is already listed, so it is not counted.
    hear_paraphrases(&mut rt, &[v(43, 3, 17), v(45, 8, 28), v(43, 3, 18)]);
    assert_eq!(rt.find_all_by_role("button", "Apply updates (2)").len(), 1);
    click(&mut rt, "paraphrase-apply");
    assert_eq!(listed(&rt)[..2], [v(43, 3, 17), v(43, 3, 18)]);
    assert!(rt.find("paraphrase-apply").is_none());
    assert!(rt.state.core.feeds.paraphrases_frozen, "the pointer is still in the section");
}

#[test]
fn each_section_clears_and_comes_back_alone() {
    let mut rt = desk(true);
    let (direct, paraphrases) = (rt.state.core.feeds.direct.clone(), rt.state.core.feeds.paraphrases.clone());
    click(&mut rt, "paraphrase-clear");
    assert!(rt.state.core.feeds.paraphrases.is_empty());
    assert_eq!(rt.state.core.feeds.direct, direct);
    assert_eq!(rt.state.ui.toast.as_ref().unwrap().text, "Paraphrases cleared");
    wait(&mut rt, 7.0);
    click(&mut rt, "toast-undo");
    assert_eq!(rt.state.core.feeds.paraphrases, paraphrases);
    assert!(rt.find("toast").is_none());

    click(&mut rt, "direct-clear");
    assert!(rt.state.core.feeds.direct.is_empty());
    assert_eq!(rt.state.core.feeds.paraphrases, paraphrases);
    wait(&mut rt, 8.1);
    assert!(rt.find("toast-undo").is_none(), "Undo is offered for 8 s");
    assert!(!rt.state.core.feeds.can_undo_clear(CardKind::Direct, rt.state.now));
}

#[test]
fn clearing_both_sections_in_a_row_can_undo_both() {
    let mut rt = desk(true);
    click(&mut rt, "direct-clear");
    click(&mut rt, "paraphrase-clear");
    assert_eq!(rt.state.ui.toast.as_ref().unwrap().text, "Direct references and Paraphrases cleared");
    click(&mut rt, "toast-undo");
    assert_eq!((rt.state.core.feeds.direct.len(), rt.state.core.feeds.paraphrases.len()), (3, 3));
}

#[test]
fn old_paraphrases_leave_without_any_other_event() {
    let mut rt = desk(true);
    rt.state.core.feeds.limits.retain_ms = 60_000;
    wait(&mut rt, 1.1);
    assert_eq!(listed(&rt), [v(19, 23, 1)], "only the one heard in the last minute");
}

#[test]
fn queue_and_dismiss_go_through_core() {
    let mut rt = desk(true);
    let preview = rt.state.core.preview;
    let target = key_of(&rt, v(62, 4, 9));
    hover(&mut rt, &target);
    click(&mut rt, &format!("{target}-queue"));
    let row = rt.state.core.queue.last().unwrap();
    assert_eq!((row.passage, row.origin), (v(62, 4, 9), rhema_core::QueueOrigin::Paraphrase));
    assert_eq!(rt.state.core.preview, preview);
    click(&mut rt, &format!("{target}-dismiss"));
    assert!(!listed(&rt).contains(&v(62, 4, 9)));
    hear_paraphrases(&mut rt, &[v(62, 4, 9)]);
    assert_eq!(rt.state.core.feeds.pending_count(), 0, "a dismissed verse stays away for 10 s");
}

#[test]
fn the_updates_pill_fits_beside_clear_at_every_window_width() {
    for (w, h) in [(1280.0, 800.0), (1512.0, 945.0), (1920.0, 1200.0)] {
        let mut rt = crate::app(crate::Setup { with_demo: true, ..Default::default() }, |_| None).headless_runtime((w, h), Env::new(true, 1.0));
        settle(&mut rt);
        let clear = rt.find("paraphrase-clear").expect("clear");
        let target = key_of(&rt, v(19, 23, 1));
        hover(&mut rt, &target);
        let batch: Vec<Passage> = (11..=25).map(|n| v(1, 1, n)).collect();
        hear_paraphrases(&mut rt, &batch);
        assert!(rt.find("paraphrase-apply").is_some());
        assert_eq!(rt.find("paraphrase-clear"), Some(clear), "Clear stays put at {w}");
    }
}
