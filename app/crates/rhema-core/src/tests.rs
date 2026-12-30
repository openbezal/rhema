//! Reducer tests: Present / Preview / Clear / Black / Queue / Follow × Auto / intent precedence.

use std::collections::HashMap;
use std::sync::Arc;

use crate::*;

/// A tiny Bible: John 3 has 36 verses, John 4 has 54, John 21 has 25; KJV has all, YOR lacks 3:17.
struct Fake { texts: HashMap<(String, PassageRef), Arc<str>> }
impl Fake {
    fn new() -> Self {
        let mut texts = HashMap::new();
        for code in ["KJV", "YOR"] {
            for (ch, max) in [(3u16, 36u16), (4, 54), (21, 25)] {
                for v in 1..=max {
                    if code == "YOR" && ch == 3 && v == 17 { continue; }
                    texts.insert((code.to_string(), PassageRef { book: 43, chapter: ch, verse: v }), Arc::from(format!("{code} {ch}:{v}")));
                }
            }
        }
        Self { texts }
    }
}
impl VerseLookup for Fake {
    fn text(&self, code: &TranslationCode, v: PassageRef) -> Option<Arc<str>> { self.texts.get(&(code.as_str().to_string(), v)).cloned() }
    fn max_verse(&self, book: u8, ch: u16) -> Option<u16> {
        (book == 43).then_some(()).and(match ch { 3 => Some(36), 4 => Some(54), 21 => Some(25), _ => None })
    }
    fn has_translation(&self, c: &TranslationCode) -> bool { matches!(c.as_str(), "KJV" | "YOR") }
}

fn kjv() -> TranslationCode { TranslationCode::new("KJV").unwrap() }
fn j(ch: u16, v: u16) -> Passage { Passage::verse(PassageRef::new(43, ch, v).unwrap()) }
const UI: Source = Source::Operator(OperatorVia::Ui);
fn act(c: &mut Core, b: &Fake, a: Action) -> (Outcome, Vec<Effect>) { c.apply(Input::Action { action: a, source: UI }, b) }

#[test]
fn click_previews_and_present_goes_live_with_one_render() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let (o, fx) = act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    assert_eq!(o, Outcome::Applied);
    assert!(fx.is_empty(), "preview never renders the program");
    assert_eq!(c.live_passage(), None);
    let (o, fx) = act(&mut c, &b, Action::PresentPreview);
    assert_eq!(o, Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    assert_eq!(fx.len(), 1);
    match &c.live.content { LiveContent::Scripture { verses, .. } => assert_eq!(&*verses[0].primary, "KJV 3:16"), _ => panic!() }
}

#[test]
fn unknown_verse_is_rejected_not_blank() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let (o, fx) = act(&mut c, &b, Action::PresentPassage(j(4, 60)));
    assert!(matches!(o, Outcome::Rejected(_)));
    assert!(fx.is_empty());
    assert_eq!(c.live.rev, PresentRev(0));
}

#[test]
fn next_crosses_chapters_and_stops_at_book_end() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 36)));
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_passage(), Some(j(4, 1)));
    act(&mut c, &b, Action::VersePrev);
    assert_eq!(c.live_passage(), Some(j(3, 36)));
    act(&mut c, &b, Action::PresentPassage(j(21, 25)));
    assert_eq!(act(&mut c, &b, Action::VerseNext).0, Outcome::NoOp("End of book"));
}

#[test]
fn next_after_a_range_starts_after_its_last_verse() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let range = Passage::range(PassageRef::new(43, 3, 16).unwrap(), 18).unwrap();
    act(&mut c, &b, Action::PresentPassage(range));
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_passage(), Some(j(3, 19)));
}

#[test]
fn clear_bumps_rev_and_black_keeps_live_underneath() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::Black);
    assert!(c.black);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    let rev = c.live.rev;
    act(&mut c, &b, Action::Clear);
    assert!(c.live.rev > rev);
    assert_eq!(c.live_passage(), None);
    assert_eq!(act(&mut c, &b, Action::Clear).0, Outcome::NoOp("already cleared"));
}

#[test]
fn going_live_without_outputs_asks_first() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    assert!(matches!(act(&mut c, &b, Action::LiveToggle).0, Outcome::NeedsConfirm(_)));
    assert!(!c.on_air);
    c.apply(Input::Confirmed(Action::LiveToggle), &b);
    assert!(c.on_air);
}

#[test]
fn going_live_seeds_live_from_preview() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    act(&mut c, &b, Action::LiveSet(true));
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn going_live_after_explicit_clear_stays_clear() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::Clear);
    act(&mut c, &b, Action::PreviewSet(j(3, 17)));
    act(&mut c, &b, Action::LiveSet(true));
    assert_eq!(c.live_passage(), None);
}

#[test]
fn queue_dedups_and_steps_from_live() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    for v in [16, 17, 18] { act(&mut c, &b, Action::PreviewSet(j(3, v))); act(&mut c, &b, Action::QueueAdd); }
    act(&mut c, &b, Action::PreviewSet(j(3, 17)));
    assert_eq!(act(&mut c, &b, Action::QueueAdd).0, Outcome::NoOp("already in the queue"));
    assert_eq!(c.queue.len(), 3);
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    act(&mut c, &b, Action::QueueNext);
    assert_eq!(c.live_passage(), Some(j(3, 18)));
    assert_eq!(act(&mut c, &b, Action::QueueNext).0, Outcome::NoOp("end of queue"));
}

fn detect_now(c: &mut Core, b: &Fake, p: Passage) -> Outcome { let seen = c.live.rev; detect(c, b, p, seen) }

fn detect(c: &mut Core, b: &Fake, p: Passage, seen: PresentRev) -> Outcome {
    c.apply(Input::Detected { passage: p, kind: AutoKind::Detection, session: c.session, seen }, b).0
}

#[test]
fn follow_and_auto_table() {
    let b = Fake::new();
    // off/off: nothing moves
    let mut c = Core::new(kjv());
    assert_eq!(detect_now(&mut c, &b, j(3, 16)), Outcome::NoOp("Follow and Auto are off"));
    assert_eq!((c.preview, c.live_passage()), (None, None));
    // follow only: preview moves, live untouched
    let mut c = Core::new(kjv()); c.follow = true;
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!((c.preview, c.live_passage()), (Some(j(3, 16)), None));
    // auto only: live moves, preview untouched
    let mut c = Core::new(kjv()); c.auto = true;
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!((c.preview, c.live_passage()), (None, Some(j(3, 16))));
    assert!(!c.live.by_operator);
    // both
    let mut c = Core::new(kjv()); c.auto = true; c.follow = true;
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!((c.preview, c.live_passage()), (Some(j(3, 16)), Some(j(3, 16))));
}

#[test]
fn automatic_never_overrides_a_later_operator_decision() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.auto = true;
    act(&mut c, &b, Action::PresentPassage(j(3, 1)));
    let seen = c.live.rev;
    act(&mut c, &b, Action::Clear); // operator clears after the detection was produced
    assert_eq!(detect(&mut c, &b, j(3, 16), seen), Outcome::NoOp("operator acted since"));
    assert_eq!(c.live_passage(), None);
    // a fresh detection produced after the clear may present
    let seen = c.live.rev;
    assert_eq!(detect(&mut c, &b, j(3, 16), seen), Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn stale_session_and_unverified_detections_are_dropped() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.auto = true;
    let seen = c.live.rev;
    let r = c.apply(Input::Detected { passage: j(3, 16), kind: AutoKind::Detection, session: SessionRev(9), seen }, &b).0;
    assert_eq!(r, Outcome::NoOp("stale session"));
    assert_eq!(detect_now(&mut c, &b, j(4, 60)), Outcome::NoOp("no verified text"));
}

#[test]
fn translation_change_re_resolves_live_and_secondary_never_blocks_primary() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::SecondarySet(Some(TranslationCode::new("YOR").unwrap())));
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    match &c.live.content { LiveContent::Scripture { verses, .. } => { assert_eq!(&*verses[0].primary, "KJV 3:17"); assert!(verses[0].secondary.is_none()); } _ => panic!() }
    act(&mut c, &b, Action::SecondarySet(None));
    act(&mut c, &b, Action::TranslationSet(TranslationCode::new("YOR").unwrap()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::TranslationSet(kjv()));
    match &c.live.content { LiveContent::Scripture { verses, primary, .. } => { assert_eq!(primary.as_str(), "KJV"); assert_eq!(&*verses[0].primary, "KJV 3:16"); } _ => panic!() }
    assert!(matches!(act(&mut c, &b, Action::SecondarySet(Some(kjv()))).0, Outcome::Rejected(_)));
}
