//! Verses split into parts: one step for every output.

use super::*;

#[test]
fn next_and_previous_step_through_pages_before_verses() {
    let (mut c, b) = (Core::new(kjv()), Fake::new());
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    let rev = c.live.rev;
    assert_eq!(c.live_page(), (0, 1), "one page until the compositor counts them");
    c.apply(Input::LivePages { rev, count: 3 }, &b);
    let (_, fx) = act(&mut c, &b, Action::VerseNext);
    assert_eq!(fx, vec![Effect::Page { rev, page: 1 }], "the page changes, Live does not");
    // A late report of the same count must not send the operator back to page 1.
    c.apply(Input::LivePages { rev, count: 3 }, &b);
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_page(), (2, 3));
    act(&mut c, &b, Action::VersePrev);
    assert_eq!(c.live_page(), (1, 3));
    // Fewer pages after an output changed: never past the end.
    act(&mut c, &b, Action::VerseNext);
    c.apply(Input::LivePages { rev, count: 2 }, &b);
    assert_eq!(c.live_page(), (1, 2));
    act(&mut c, &b, Action::VerseNext);
    assert_ne!(c.live.rev, rev, "after the last page comes the next verse");
    assert_eq!(c.live_page(), (0, 1));
    assert_eq!(c.apply(Input::LivePages { rev, count: 9 }, &b).0, Outcome::NoOp("stale pages"));
    // Clear has no pages.
    act(&mut c, &b, Action::Clear);
    c.apply(Input::LivePages { rev: c.live.rev, count: 4 }, &b);
    assert_eq!(c.live_page(), (0, 1));
}

#[test]
fn stepping_back_begins_with_the_last_part_and_presenting_with_the_first() {
    let (mut c, b) = (Core::new(kjv()), Fake::new());
    act(&mut c, &b, Action::LiveSet(true));
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    let (_, fx) = act(&mut c, &b, Action::VersePrev);
    let rev = c.live.rev;
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    assert!(fx.contains(&Effect::Page { rev, page: u16::MAX }), "with the verse itself: its first part is never seen");
    let (_, fx) = c.apply(Input::LivePages { rev, count: 3 }, &b);
    assert_eq!((c.live_page(), fx), ((2, 3), vec![Effect::Page { rev, page: 2 }]));
    // The output with the most parts is turned off, then on again.
    c.apply(Input::LivePages { rev, count: 2 }, &b);
    assert_eq!(c.live_page(), (1, 2), "fewer steps: the last of them");
    let (_, fx) = c.apply(Input::LivePages { rev, count: 3 }, &b);
    assert_eq!((c.live_page(), fx), ((2, 3), vec![]), "it comes back at its part and nobody was asked to move");
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    assert_eq!(c.live_page().0, 0, "presenting starts from the first part, even the same verse");
}

#[test]
fn clear_and_live_off_come_back_to_the_same_part() {
    let (mut c, b) = (Core::new(kjv()), Fake::new());
    act(&mut c, &b, Action::LiveSet(true));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    c.apply(Input::LivePages { rev: c.live.rev, count: 3 }, &b);
    act(&mut c, &b, Action::VerseNext);
    act(&mut c, &b, Action::Clear);
    let (_, fx) = act(&mut c, &b, Action::Restore);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    assert!(fx.contains(&Effect::Page { rev: c.live.rev, page: 1 }), "{fx:?}");
    c.apply(Input::LivePages { rev: c.live.rev, count: 3 }, &b);
    assert_eq!(c.live_page(), (1, 3));
    for on in [false, true] {
        act(&mut c, &b, Action::LiveSet(on));
        assert_eq!(c.live_page(), (1, 3), "LIVE {on}");
    }
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_page(), (2, 3));
    act(&mut c, &b, Action::SessionNew);
    assert_eq!(act(&mut c, &b, Action::Restore).0, Outcome::NoOp("nothing was cleared"));
}

#[test]
fn hearing_the_live_verse_again_leaves_its_parts_alone() {
    let (mut c, b) = (Core::new(kjv()), Fake::new());
    act(&mut c, &b, Action::AutoSet(true));
    let hear = |c: &mut Core, p| {
        let (session, seen) = (c.session, c.seen());
        c.apply(Input::Detected { passage: p, kind: AutoKind::Detection, session, seen }, &b)
    };
    hear(&mut c, j(3, 16));
    let rev = c.live.rev;
    c.apply(Input::LivePages { rev, count: 2 }, &b);
    act(&mut c, &b, Action::VerseNext);
    let (_, fx) = hear(&mut c, j(3, 16));
    assert_eq!((c.live.rev, c.live_page()), (rev, (1, 2)), "still on part 2");
    assert!(!fx.iter().any(|e| matches!(e, Effect::Page { .. } | Effect::Render(_))), "{fx:?}");
}

// ---- holding Direct references, and listening ----
