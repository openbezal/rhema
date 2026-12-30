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
    assert_eq!(
        refs(&s.say("Turn with me to 1 Kings 18:1")),
        vec!["1KI 18:1"]
    );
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

#[test]
fn a_partial_that_is_only_a_number_does_not_fire() {
    // "3 things stand out" first arrives as the partial "3"; it must not complete a parked
    // Genesis 3 and go on air before the rest of the sentence is heard.
    let mut s = Session::kjv();
    s.set_auto(true);
    s.at(1_000).say("Let's look at Genesis 3.");
    assert!(refs(&s.at(3_000).partial("3")).is_empty());
    assert!(refs(&s.at(3_500).say("3 things stand out")).is_empty());
    assert_eq!(live(&s), None);

    // The final still completes the parked reference.
    let mut s = Session::kjv();
    s.at(1_000).say("Genesis 3");
    assert!(refs(&s.at(2_000).partial("15")).is_empty());
    assert_eq!(refs(&s.at(2_500).say("15")), vec!["GEN 3:15"]);
}

#[test]
fn a_rejected_bookless_verse_does_not_extend_context() {
    // DET-42: context resolves continuations for 90 s. A verse that does not exist is not a
    // confirmed address and must not restart that clock.
    let mut s = in_first_kings();
    assert!(refs(&s.at(80_000).say("verse 99")).is_empty());
    assert!(refs(&s.at(160_000).say("verse 6")).is_empty());

    let mut s = in_first_kings();
    assert!(refs(&s.at(80_000).say("chapter 99 verse 1")).is_empty());
    assert!(refs(&s.at(160_000).say("18:6")).is_empty());

    // An explicitly named book still becomes correction context (RC-41).
    let mut s = Session::kjv();
    assert!(refs(&s.say("Revelation 20:22")).is_empty());
    assert_eq!(refs(&s.at(5_000).say("22:20")), vec!["REV 22:20"]);
}

#[test]
fn a_withdrawn_card_can_be_cited_again_at_once() {
    let mut s = Session::kjv();
    assert_eq!(refs(&s.at(1_000).partial("John 3:16")), vec!["JHN 3:16"]);
    let ev = s.at(1_500).say("John 3:18");
    assert!(
        ev.iter()
            .any(|e| matches!(&e.event, DetectionEvent::Withdrawn { .. }))
    );
    assert_eq!(refs(&s.at(2_500).say("John 3:16")), vec!["JHN 3:16"]);
}

#[test]
fn spoken_one_oh_five_without_hyphens_is_105() {
    let mut s = Session::kjv();
    assert_eq!(
        refs(&s.say("Psalm 119 verse one oh five")),
        vec!["PSA 119:105"]
    );
    assert_eq!(
        refs(&s.at(10_000).say("Psalm one hundred nineteen one oh five")),
        vec!["PSA 119:105"]
    );
}

#[test]
fn paraphrase_jobs_carry_the_revision_they_were_made_under() {
    use rhema_detect::{Input, Transcript};
    let mut s = Session::kjv();
    let out = s.detector.handle(Input::Transcript(Transcript {
        session: SessionRev(4),
        run: RunId(9),
        utterance: 1,
        seq: 0,
        text: "the Lord is my shepherd".into(),
        is_final: true,
    }));
    let job = out.paraphrase.expect("a paraphrase job");
    assert_eq!((job.session, job.run), (SessionRev(4), RunId(9)));
}
