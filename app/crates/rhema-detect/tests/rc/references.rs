//! Spoken references (RC-01…33).

use super::*;

#[test]
fn rc_01() {
    assert_eq!(
        one("Jesus said in John 3:16 that God loved the world"),
        v(&["JHN 3:16"])
    );
}

#[test]
fn rc_02() {
    assert_eq!(
        one("Let's read Romans 8:28-30 together"),
        v(&["ROM 8:28-30"])
    );
}

#[test]
fn rc_03() {
    assert_eq!(
        one("Paul wrote in 1 Corinthians 13:4 about love"),
        v(&["1CO 13:4"])
    );
}

#[test]
fn rc_04() {
    assert_eq!(
        one("David in Psalm thirty two verse one now says"),
        v(&["PSA 32:1"])
    );
}

#[test]
fn rc_05() {
    assert_eq!(
        one("Isaiah chapter fifty three verse five"),
        v(&["ISA 53:5"])
    );
}

#[test]
fn rc_06() {
    let mut s = Session::kjv();
    s.set_auto(true);
    let ev = s
        .at(0)
        .say("Compare John 3:16 with Romans 5:8 for understanding");
    assert_eq!(d(&ev), v(&["JHN 3:16", "ROM 5:8"]));
    let target: Vec<String> = ev
        .iter()
        .filter_map(|e| match &e.event {
            DetectionEvent::Direct(c) if c.auto_target => Some(fmt_ref(&c.passage)),
            _ => None,
        })
        .collect();
    assert_eq!(
        target,
        v(&["ROM 5:8"]),
        "DET-74: tie goes to the latest spoken"
    );
    assert_eq!(
        s.core.live_passage().map(|p| fmt_ref(&p)),
        Some("ROM 5:8".into())
    );
}

#[test]
fn rc_07() {
    assert_eq!(
        one("Please open your bibles to Ephesians chapter 6 verse 10"),
        v(&["EPH 6:10"])
    );
}

#[test]
fn rc_08() {
    assert_eq!(one("open to Galatians 5 12"), v(&["GAL 5:12"]));
    assert_eq!(one("open to Galatians 5 1"), v(&["GAL 5:1"]));
    assert_eq!(one("turn to John 3 5"), v(&["JHN 3:5"]));
    assert_eq!(one("Romans 8 1 is our text"), v(&["ROM 8:1"]));
}

#[test]
fn rc_09() {
    assert_eq!(
        one("David in Psalm 1 1 2 verse one now says"),
        v(&["PSA 112:1"])
    );
}

#[test]
fn rc_10() {
    assert_eq!(one("Psalm 1 36 verse 1."), v(&["PSA 136:1"]));
    assert_eq!(one("Psalm 2 3 verse 4"), v(&["PSA 23:4"]));
    assert_eq!(one("Psalm 5 verse 10"), v(&["PSA 5:10"]));
}

#[test]
fn rc_11() {
    let got = one("Jude 9 9 verse 1");
    assert!(!got.iter().any(|r| r.starts_with("JUD 99")), "{got:?}");
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn rc_12() {
    let got = one("Let's open our Bibles to Psalms chapter 100 and Psalm 1 36 verse 1");
    assert!(got.contains(&"PSA 136:1".to_owned()), "{got:?}");
}

#[test]
fn rc_13() {
    assert_eq!(
        steps(&["Psalm one nineteen", "verse 105"]),
        vec![v(NONE), v(&["PSA 119:105"])]
    );
}

#[test]
fn rc_14() {
    assert_eq!(one("we read in Isaiah 45:19"), v(&["ISA 45:19"]));
    assert_eq!(one("Isaiah 45 and 19"), v(&["ISA 45:19"]));
}

#[test]
fn rc_15() {
    let mut s = Session::kjv();
    let ev = s.at(0).say("Filipians chapter 4 verse 13");
    assert_eq!(d(&ev), v(&["PHP 4:13"]));
    assert!(ev.iter().any(|e| matches!(&e.event, DetectionEvent::Direct(c) if c.origin == Origin::Fuzzy && (c.confidence - 0.88).abs() < 1e-6)));
}

#[test]
fn rc_16() {
    let mut s = after("1 Kings 18:1");
    assert_eq!(
        d(&next(&mut s, "John's gospel chapter three verse sixteen")),
        v(&["JHN 3:16"])
    );
}

#[test]
fn rc_17() {
    assert_eq!(one("John 3:16-99"), v(&["JHN 3:16"]));
}

#[test]
fn rc_18() {
    assert_eq!(one("John 3 verse twenty-two"), v(&["JHN 3:22"]));
    assert_eq!(
        one("Romans 8 verses twenty-eight to thirty"),
        v(&["ROM 8:28-30"])
    );
}

#[test]
fn rc_19() {
    assert_eq!(one("Let's turn to Romans 8:28"), v(&["ROM 8:28"]));
    assert_eq!(one("The bible says in John 3:16"), v(&["JHN 3:16"]));
    assert_eq!(one("Now look at Genesis 1:1"), v(&["GEN 1:1"]));
}

#[test]
fn rc_20() {
    let mut s = Session::kjv();
    assert!(d(&s.at(0).say("Genesis 3 is about the fall of man")).is_empty());
    let park = s.detector.context().parked.expect("parked");
    assert_eq!((park.book, park.chapter), (1, 3));
}

#[test]
fn rc_21() {
    assert_eq!(
        steps(&["Genesis 3", "verse 15"]),
        vec![v(NONE), v(&["GEN 3:15"])]
    );
}

#[test]
fn rc_22() {
    assert_eq!(steps(&["Genesis 3", "Genesis 3"]), vec![v(NONE), v(NONE)]);
}

#[test]
fn rc_23() {
    assert_eq!(
        steps(&["Genesis 3", "let's look at John 1", "verse 2"]),
        vec![v(NONE), v(NONE), v(&["JHN 1:2"])]
    );
}

#[test]
fn rc_24() {
    assert_eq!(
        steps(&["Genesis 3", "something unrelated", "verse 2"]),
        vec![v(NONE), v(NONE), v(NONE)]
    );
}

#[test]
fn rc_25() {
    assert_eq!(
        steps(&[
            "God had put in his mouth. Acts",
            "chapter three, and I'm reading from verse",
            "22. Acts three, for Moses truly"
        ]),
        vec![v(NONE), v(NONE), v(&["ACT 3:22"])]
    );
}

#[test]
fn rc_26() {
    assert_eq!(
        steps(&["let's read Acts", "chapter 3 verse 22"]),
        vec![v(NONE), v(&["ACT 3:22"])]
    );
}

#[test]
fn rc_27() {
    assert_eq!(
        steps(&["turn to Acts", "3", "22"]),
        vec![v(NONE), v(NONE), v(&["ACT 3:22"])]
    );
}

#[test]
fn rc_28() {
    assert_eq!(
        steps(&["Let us turn to Romans chapter 8", "verse 28"]),
        vec![v(NONE), v(&["ROM 8:28"])]
    );
}

#[test]
fn rc_29() {
    assert_eq!(
        steps(&["Psalm", "Psalm 103 verse 5."]),
        vec![v(NONE), v(&["PSA 103:5"])]
    );
}

#[test]
fn rc_30() {
    let mut s = Session::kjv();
    let mut all = d(&s.at(0).partial("Psalm 15 verse 4. Psalm 13"));
    all.extend(d(&s.at(500).say("Psalm 15 verse 4.")));
    assert_eq!(all, v(&["PSA 15:4"]));
    assert!(d(&next(&mut s, "verse 4")).iter().all(|r| r != "PSA 13:4"));
}

#[test]
fn rc_31() {
    assert_eq!(
        steps(&["John", "three", "verse sixteen"]),
        vec![v(NONE), v(NONE), v(&["JHN 3:16"])]
    );
}

#[test]
fn rc_32() {
    let mut s = Session::kjv();
    assert!(d(&s.at(0).say("Revelation chapter 20")).is_empty());
    assert_eq!(d(&s.at(16_000).say("verse 2")), v(&["REV 20:2"]));
}

#[test]
fn rc_33() {
    assert_eq!(
        steps(&["Genesis 3", "and I'm reading from verse 15"]),
        vec![v(NONE), v(&["GEN 3:15"])]
    );
}
