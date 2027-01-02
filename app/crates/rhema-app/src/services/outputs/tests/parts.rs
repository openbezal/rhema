//! Long verses: every output splits for itself, and all of them share one step (OUT-07, OUT-08).

use rhema_core::{AutoKind, Input, TranslationCode, VerseLookup};
use rhema_ui::BibleView;
use rhema_program::Theme;
use rune::{Key, KeyEvent, Mods};

use super::*;

const ESTHER_8_9: Passage = Passage { book: 17, chapter: 8, start: 9, end: 9 };
const ESTHER_8_8: Passage = Passage { book: 17, chapter: 8, start: 8, end: 8 };
const ESTHER_8_10: Passage = Passage { book: 17, chapter: 8, start: 10, end: 10 };

/// Esther 8:4–17 in the King James Version, so the test does not need an installed Bible.
pub(super) struct Esther(pub TranslationCode);

impl VerseLookup for Esther {
    fn text(&self, _: &TranslationCode, r: PassageRef) -> Option<Arc<str>> {
        if (r.book, r.chapter) != (17, 8) {
            return None;
        }
        let text = include_str!("esther-8-kjv.txt").lines().find_map(|l| l.split_once('|').filter(|(v, _)| *v == r.verse.to_string()))?.1;
        Some(text.into())
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        ((book, chapter) == (17, 8)).then_some(17)
    }
    fn has_translation(&self, c: &TranslationCode) -> bool {
        *c == self.0
    }
}

impl BibleView for Esther {
    fn translations(&self) -> Vec<TranslationCode> {
        vec![self.0.clone()]
    }
    fn keyword_search(&self, _: &TranslationCode, _: &str, _: usize) -> Vec<PassageRef> {
        vec![]
    }
}

fn reading(outputs: Vec<OutputSpec>) -> Desk {
    let bible = Arc::new(Esther(TranslationCode::new("KJV").unwrap()));
    desk_from(with(outputs), true, crate::Setup { bible: Some(bible), ..Default::default() })
}

/// "Full" keeps the verse whole, "Lower Thirds" splits it, and "Narrow" needs more parts still.
fn esther(narrow: bool) -> Desk {
    let mut outputs = vec![
        OutputSpec { main: true, ..ndi(1, "Full", theme::CLASSIC_DARK) },
        OutputSpec { see_through: true, ..ndi(2, "Lower Thirds", theme::LOWER_THIRDS) },
    ];
    outputs.push(OutputSpec { see_through: true, enabled: narrow, ..ndi(3, "Narrow", "narrow") });
    let mut d = reading(outputs);
    let mut t = Theme::lower_thirds();
    t.id = "narrow".into();
    t.primary.size *= 1.7;
    d.svc.set_themes([t]);
    d.on_air();
    d
}

impl Desk {
    fn step(&self) -> (u16, u16) {
        self.rt.state.core.live_page()
    }
    fn present(&mut self, p: Passage) {
        self.act(Action::PresentPassage(p));
        self.counted();
    }
    /// Wait until the outputs have counted the parts of what is Live.
    fn counted(&mut self) {
        let rev = self.rt.state.core.live.rev;
        self.until("the parts are counted", |d| d.rt.state.core.pages.rev == rev && d.rt.state.core.pages.count > 0 && d.svc.parts().rev == rev && d.svc.wait_idle(Duration::ZERO));
        self.rt.frame(0.005);
    }
    fn shows(&mut self, name: &str, part: u16) {
        self.until(&format!("{name} shows part {}", part + 1), |d| d.net.last(name).is_some_and(|s| s.page == part));
    }
    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent { key, mods: Mods::NONE });
        self.rt.frame(0.005);
    }
    fn line(&self) -> String {
        self.rt.state.outputs.part_line(self.step()).unwrap_or_default()
    }
    fn of(&self, id: u32) -> u16 {
        self.svc.parts().of(OutputId(id))
    }
}

#[test]
fn esther_8_9_splits_on_the_lower_third_while_the_full_screen_keeps_it_whole() {
    let mut d = esther(false);
    d.act(Action::PreviewSet(ESTHER_8_9));
    d.until("Preview knows the parts", |d| d.rt.state.outputs.preview_line().is_some());
    let staged = d.rt.state.outputs.preview_line();
    d.act(Action::PresentPreview);
    d.counted();
    let n = d.of(2);
    assert!((2..=3).contains(&n), "{n} parts");
    assert_eq!(staged, Some(format!("Lower Thirds: {n} parts")));
    d.all_show_live(&["Full", "Lower Thirds"]);
    assert_eq!((d.of(1), d.step()), (1, (0, n)), "the full screen shows it whole");
    assert_eq!(d.line(), format!("Lower Thirds: part 1 of {n}"));
    // Live display marks the same words the lower third shows.
    let ends = d.rt.state.outputs.split_of(d.rt.state.core.live.rev).cloned().expect("split");
    assert_eq!(ends.primary.len(), usize::from(n));
    let LiveContent::Scripture { verses, .. } = &d.rt.state.core.live.content else { panic!("a verse") };
    let primary = verses[0].primary.clone();
    assert_eq!(ends.primary.last(), Some(&primary.split_whitespace().count()), "every word belongs to a part");
    let part = d.net.last("Lower Thirds").unwrap();
    let whole = d.net.last("Full").unwrap();
    let (rev, drawn) = (d.rev(), d.svc.compositor().renders);

    // Next changes the lower third only.
    for p in 1..n {
        d.key(Key::Right);
        assert_eq!((d.step(), d.rev(), d.line()), ((p, n), rev, format!("Lower Thirds: part {} of {n}", p + 1)));
        d.shows("Lower Thirds", p);
        d.rt.frame(0.005);
        let (_, part) = d.rt.find("on-air-part").expect("the part on air is marked");
        let (_, list) = d.rt.find("live-display-scroll").expect("Live display");
        // Both are middles. The list reaches down to the window's edge, 8 px from the bottom.
        let half = 945.0 - 8.0 - list;
        assert!((part - list).abs() < half / 2.0, "part {} starts in view: {part}, list {list} ± {half}", p + 1);
    }
    d.run_for(Duration::from_millis(200));
    assert!(d.net.last("Lower Thirds").unwrap().pixels != part.pixels);
    let same = d.net.last("Full").unwrap();
    assert!(Arc::ptr_eq(&same.pixels, &whole.pixels), "the very same picture");
    assert_eq!(d.svc.compositor().renders, drawn + u64::from(n - 1), "nothing else was drawn");

    // Looking at the lower third, it needs no name, and its own monitor counts nothing extra.
    d.update(|s| desk::set_monitor(s, OutputId(2)));
    assert_eq!(d.line(), format!("Part {n} of {n}"));
    d.update(|s| desk::set_monitor(s, OutputId(1)));

    // The next press takes both to the next verse, from its beginning.
    d.key(Key::Right);
    assert_eq!(d.rt.state.core.live_passage(), Some(ESTHER_8_10));
    d.all_show_live(&["Full", "Lower Thirds"]);
    d.shows("Lower Thirds", 0);

    // And back: the last part of Esther 8:9 first, and never its first part in between.
    let from = d.net.with("Lower Thirds", |f| f.shots.len());
    d.key(Key::Left);
    d.counted();
    assert_eq!((d.rt.state.core.live_passage(), d.step()), (Some(ESTHER_8_9), (n - 1, n)));
    d.all_show_live(&["Full", "Lower Thirds"]);
    d.shows("Lower Thirds", n - 1);
    let rev = d.rev();
    d.net.with("Lower Thirds", |f| assert!(f.shots[from..].iter().all(|s| s.rev != rev || s.page == n - 1), "an earlier part was seen"));
    for p in (0..n - 1).rev() {
        d.key(Key::Left);
        assert_eq!((d.step().0, d.rev()), (p, rev));
    }
    d.key(Key::Left);
    assert_eq!(d.rt.state.core.live_passage(), Some(ESTHER_8_8));
}

#[test]
fn an_output_can_come_and_go_mid_verse_without_the_others_changing() {
    let mut d = esther(true);
    d.present(ESTHER_8_9);
    let (two, many) = (d.of(2), d.of(3));
    assert!(d.of(1) == 1 && two > 1 && many > two, "three different splits: 1, {two}, {many}");
    assert_eq!((d.step().1, d.line()), (many, format!("Narrow: part 1 of {many}")));
    for step in 1..many {
        d.act(Action::VerseNext);
        d.shows("Narrow", step);
        d.shows("Lower Thirds", step.min(two - 1));
        d.shows("Full", 0);
    }
    let before = ["Full", "Lower Thirds"].map(|n| d.net.last(n).unwrap().pixels);
    let same = |d: &Desk| ["Full", "Lower Thirds"].map(|n| d.net.last(n).unwrap().pixels).iter().zip(&before).all(|(a, b)| Arc::ptr_eq(a, b));

    // The one with the most parts is turned off at its last part, and on again.
    let turn = |d: &mut Desk, on| {
        d.update(|s| {
            desk::set_enabled(s, OutputId(3), on);
            desk::answer(s, true);
        });
    };
    turn(&mut d, false);
    d.until("the steps follow what still runs", |d| d.step() == (two - 1, two));
    assert!(same(&d));
    let shots = d.net.with("Narrow", |f| f.shots.len());
    turn(&mut d, true);
    d.until("they count it again", |d| d.step().1 == many);
    assert_eq!(d.step().0, many - 1, "where it was");
    d.until("it sends again", |d| d.net.with("Narrow", |f| f.shots.len() > shots));
    d.shows("Narrow", many - 1);
    assert!(same(&d), "the others never changed");

    // Clear and Black reach every one of them, whatever part each shows.
    d.act(Action::Black);
    d.until("Black everywhere", |d| ["Full", "Lower Thirds", "Narrow"].iter().all(|n| d.net.last(n).unwrap().is_flat()));
    d.act(Action::Black);
    d.shows("Narrow", many - 1);
    d.act(Action::Clear);
    d.all_show_live(&["Full", "Lower Thirds", "Narrow"]);
    assert_eq!((d.step(), d.line()), ((0, 1), String::new()));
}

#[test]
fn auto_never_skips_or_restarts_the_parts_of_what_is_live() {
    let mut d = esther(false);
    d.act(Action::AutoSet(true));
    let hear = |d: &mut Desk, passage| {
        let (session, seen) = (d.rt.state.core.session, d.rt.state.core.seen());
        d.update(|s| {
            rhema_ui::apply(s, Input::Detected { passage, kind: AutoKind::Detection, session, seen });
        });
    };
    hear(&mut d, ESTHER_8_9);
    d.counted();
    d.act(Action::VerseNext);
    d.shows("Lower Thirds", 1);
    let rev = d.rev();
    hear(&mut d, ESTHER_8_9);
    assert_eq!((d.rev(), d.step().0), (rev, 1), "hearing it again changes nothing");
    d.present(ESTHER_8_9);
    assert_eq!(d.step().0, 0, "presenting it does start it again");
    d.shows("Lower Thirds", 0);
}

#[test]
fn a_verse_can_be_tried_out_on_the_desk_with_no_output_running() {
    let mut d = reading(vec![OutputSpec { enabled: false, ..ndi(1, "Stream", theme::LOWER_THIRDS) }]);
    d.act(Action::LiveSet(true));
    d.update(|s| {
        rhema_ui::confirm(s);
    });
    d.present(ESTHER_8_9);
    let n = d.step().1;
    assert!(n > 1);
    assert_eq!(d.line(), format!("Part 1 of {n}"));
}
