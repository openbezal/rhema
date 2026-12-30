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
