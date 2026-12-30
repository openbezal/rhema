//! Following a reading (RC-100…114).

use super::*;

#[test]
fn rc_100() {
    let mut s = after("John 3:16");
    let ev = partial_next(&mut s, "For God sent not his Son");
    assert_eq!(adv(&ev), v(&["JHN 3:17"]));
    assert!(ev.iter().all(|e| e.from_partial));
    // The final of the same utterance does not advance again.
    let t = s.clock.now_ms() + 1_000;
    let fin = s
        .at(t)
        .say("For God sent not his Son into the world to condemn the world");
    assert!(adv(&fin).is_empty(), "{:?}", adv(&fin));
}

#[test]
fn rc_101() {
    let mut s = after("John 3:16");
    let got: Vec<Vec<String>> = ["next verse", "next", "previous verse", "go back"]
        .iter()
        .map(|t| adv(&next(&mut s, t)))
        .collect();
    assert_eq!(
        got,
        vec![
            v(&["JHN 3:17"]),
            v(&["JHN 3:18"]),
            v(&["JHN 3:17"]),
            v(&["JHN 3:16"])
        ]
    );
}

#[test]
fn rc_102() {
    let mut s = after("John 3:16");
    next(&mut s, "and look, go to verse nine where he says");
    assert_eq!(reading(&s), Some("JHN 3:9".into()));
    next(&mut s, "verse verse 5");
    assert_eq!(reading(&s), Some("JHN 3:5".into()));
}

#[test]
fn rc_103() {
    let mut s = after("John 3:16");
    s.set_auto(true);
    let live = s.core.live_passage();
    let ev = next(&mut s, "chapter 4");
    assert!(ev.iter().any(|e| matches!(&e.event, DetectionEvent::Reading(ReadingEvent::Staged { passage }) if fmt_ref(passage) == "JHN 4:1")));
    assert_eq!(reading(&s), Some("JHN 4:1".into()));
    assert_eq!(s.core.live_passage(), live, "nothing presented");
}

#[test]
fn rc_104() {
    let mut s = after("John 21:1");
    assert!(next(&mut s, "next chapter").is_empty());
    assert_eq!(reading(&s), Some("JHN 21:1".into()));
}

#[test]
fn rc_105() {
    let mut s = after("John 1:1");
    assert!(next(&mut s, "previous chapter").is_empty());
    assert_eq!(reading(&s), Some("JHN 1:1".into()));
}

#[test]
fn rc_106() {
    let mut s = after("John 3:16");
    next(&mut s, "and now let's go to the chapter");
    next(&mut s, "5 2");
    assert_eq!(reading(&s), Some("JHN 5:2".into()));
    let mut s = after("John 3:16");
    next(&mut s, "now turn with me to chapter");
    next(&mut s, "5");
    assert_eq!(reading(&s), Some("JHN 5:1".into()));
}

#[test]
fn rc_107() {
    let mut s = after("Hebrews 12:1");
    assert!(next(&mut s, "Revelation chapter 20 verse 22").is_empty());
    assert_eq!(reading(&s), Some("HEB 12:1".into()));
}

#[test]
fn rc_108() {
    let mut s = after("John 3:16-18");
    assert_eq!(adv(&next(&mut s, "next verse")), v(&["JHN 3:19"]));
}

#[test]
fn rc_109() {
    let mut s = after("John 3:16");
    s.at(181_000).say("and so we see");
    assert!(s.detector.reading_paused());
    assert_eq!(adv(&s.at(182_000).say("verse 17")), v(&["JHN 3:17"]));
    assert!(!s.detector.reading_paused());
}

#[test]
fn rc_110() {
    let mut s = after("John 3:16");
    for i in 1..=7_200u64 {
        s.at(i * 1_000).say("Àwọn ọ̀rọ̀ Ọlọ́run ni a ń kà");
        assert!(s.detector.reading_buffer_bytes() <= 8_192);
    }
}

#[test]
fn rc_111() {
    let mut s = after("John 3:16");
    let big = "Àwọn ọ̀rọ̀ ".repeat(10_000);
    s.at(1_000).say(&big);
    assert!(s.detector.reading_buffer_bytes() <= 8_192);
    assert_eq!(s.panics, 0);
}

#[test]
fn rc_112() {
    let mut s = after("John 3:16");
    assert!(next(&mut s, "chapter 30").is_empty());
    assert_eq!(reading(&s), Some("JHN 3:16".into()));
}

#[test]
fn rc_113() {
    let mut s = after("John 3:16");
    next(&mut s, "next verse");
    next(&mut s, "next verse");
    assert_eq!(reading(&s), Some("JHN 3:18".into()));
    let t = s.clock.now_ms() + 3_000;
    assert!(s.at(t).redeliver(1, "John 3:16").is_empty());
    assert_eq!(reading(&s), Some("JHN 3:18".into()));
}

#[test]
fn rc_114() {
    let mut s = after("John 3:16");
    assert_eq!(d(&next(&mut s, "Mark 3:5")), v(&["MRK 3:5"]));
    assert_eq!(reading(&s), Some("MRK 3:5".into()));
}
