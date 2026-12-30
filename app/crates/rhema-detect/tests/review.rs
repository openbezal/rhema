//! Regressions found in review: each test failed before its fix.

use rhema_core::SessionRev;
use rhema_detect::replay::{Session, direct, fmt_ref};
use rhema_detect::{DetectionEvent, Emitted, RunId};

fn refs(events: &[Emitted]) -> Vec<String> {
    direct(events).iter().map(fmt_ref).collect()
}

/// A session with Auto on and 1 Kings 18:1 accepted at t = 0 (the #175 setting).
fn in_first_kings() -> Session {
    let mut s = Session::kjv();
    s.set_auto(true);
    s.at(0);
    assert_eq!(refs(&s.say("Turn with me to 1 Kings 18:1")), vec!["1KI 18:1"]);
    s
}

fn live(s: &Session) -> Option<String> {
    s.core.live_passage().map(|p| fmt_ref(&p))
}

#[test]
fn huge_split_chapter_numbers_do_not_overflow() {
    let mut s = Session::kjv();
    for text in ["Psalm 700 50 verse 1", "Acts 999 99", "Numbers 656 10"] {
        assert!(refs(&s.say(text)).is_empty(), "{text}");
    }
    assert_eq!(s.panics, 0);
}

#[test]
fn bare_name_and_lone_number_cannot_displace_established_context() {
    // #175: a person's name, then a lone number, while 1 Kings 18 owns context.
    let mut s = in_first_kings();
    s.at(1_000).say("Obadiah was the governor");
    assert!(refs(&s.at(3_000).say("6.")).is_empty());
    assert_eq!(live(&s).as_deref(), Some("1KI 18:1"));

    let mut s = in_first_kings();
    s.at(1_000).say("James spoke about prayer");
    assert!(refs(&s.at(3_000).say("5.")).is_empty());
    assert_eq!(refs(&s.at(5_000).say("verse 3")), vec!["1KI 18:3"]);

    // With no context the cross-segment form still works (RC-27).
    let mut s = Session::kjv();
    s.say("turn to Acts");
    s.at(1_000).say("3");
    assert_eq!(refs(&s.at(2_000).say("22")), vec!["ACT 3:22"]);
}
