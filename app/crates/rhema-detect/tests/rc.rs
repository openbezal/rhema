//! The named regression cases of `docs/rewrite/03-detection.md` §5.2, table-driven on the replay
//! clock. Each test is named after its RC id. Finals unless a step says partial.

use rhema_core::{PassageRef, TranslationCode};
use rhema_detect::clock::Clock;
use rhema_detect::paraphrase::{self, VectorHit};
use rhema_detect::replay::{Session, advances, direct, fmt_ref, paraphrases, parse_ref};
use rhema_detect::testing::{FixtureBible, FixtureSearch};
use rhema_detect::{DetectionEvent, Emitted, Origin, ReadingEvent, Reason, books_mentioned};

fn d(ev: &[Emitted]) -> Vec<String> {
    direct(ev).iter().map(fmt_ref).collect()
}

fn adv(ev: &[Emitted]) -> Vec<String> {
    advances(ev).iter().map(fmt_ref).collect()
}

/// Say `text` 3 s after the previous utterance.
fn next(s: &mut Session, text: &str) -> Vec<Emitted> {
    let t = s.clock.now_ms() + 3_000;
    s.at(t).say(text)
}

fn partial_next(s: &mut Session, text: &str) -> Vec<Emitted> {
    let t = s.clock.now_ms() + 500;
    s.at(t).partial(text)
}

/// Fresh session, each text 3 s apart; the direct cards of each step.
fn steps(texts: &[&str]) -> Vec<Vec<String>> {
    let mut s = Session::kjv();
    texts.iter().map(|t| d(&next(&mut s, t))).collect()
}

/// Fresh session after `setup` was accepted.
fn after(setup: &str) -> Session {
    let mut s = Session::kjv();
    let got = d(&s.at(0).say(setup));
    assert_eq!(got.len(), 1, "setup {setup:?} gave {got:?}");
    s
}

fn one(text: &str) -> Vec<String> {
    steps(&[text]).remove(0)
}

fn v(refs: &[&str]) -> Vec<String> {
    refs.iter().map(|r| (*r).to_owned()).collect()
}

fn reading(s: &Session) -> Option<String> {
    s.detector
        .reading_position()
        .map(|r| fmt_ref(&rhema_core::Passage::verse(r)))
}

const NONE: &[&str] = &[];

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

#[test]
fn rc_40() {
    assert!(one("Revelation 20:22").is_empty());
}

#[test]
fn rc_41() {
    assert_eq!(
        steps(&["Revelation 20:22", "22:20"]),
        vec![v(NONE), v(&["REV 22:20"])]
    );
}

#[test]
fn rc_42() {
    assert_eq!(
        steps(&["Revelation 20", "22:20"]),
        vec![v(NONE), v(&["REV 22:20"])]
    );
}

#[test]
fn rc_43() {
    assert_eq!(
        steps(&["Revelation 20 22.", "22 20."]),
        vec![v(NONE), v(&["REV 22:20"])]
    );
}

#[test]
fn rc_44() {
    let got = steps(&["Revelation", "20 22", "Revelation 20 22.", "22 20."]);
    assert_eq!(got, vec![v(NONE), v(NONE), v(NONE), v(&["REV 22:20"])]);
}

#[test]
fn rc_45() {
    assert_eq!(one("Revelation 20 22. 22 20."), v(&["REV 22:20"]));
}

#[test]
fn rc_46() {
    assert_eq!(
        steps(&["Revelation chapter 20 verse 22.", "22 verse 20."]),
        vec![v(NONE), v(&["REV 22:20"])]
    );
}

#[test]
fn rc_47() {
    let mut s = Session::kjv();
    let first = "Revelation chapter 20 22 Revelation 20 22 Oh, sorry.";
    assert!(d(&s.at(0).say(first)).is_empty());
    let mut all = d(&s
        .at(1_000)
        .partial("Revelation chapter 20 22 Revelation 20 22 Oh, sorry. 22"));
    all.extend(d(&s.at(2_000).say(
        "Revelation chapter 20 22 Revelation 20 22 Oh, sorry. 22 20.",
    )));
    assert_eq!(all, v(&["REV 22:20"]));
}

#[test]
fn rc_48() {
    assert_eq!(
        steps(&["Revelation 20:22", "I meant 22 20"]),
        vec![v(NONE), v(&["REV 22:20"])]
    );
    assert_eq!(one("Revelation 20:22 I meant 22 20"), v(&["REV 22:20"]));
}

#[test]
fn rc_49() {
    assert_eq!(one("John 3:16 I meant verse 17"), v(&["JHN 3:17"]));
    assert_eq!(one("John 3:16 sorry"), v(&["JHN 3:16"]));
}

#[test]
fn rc_50() {
    assert!(one("Revelation chapter 20 … oh, sorry.").is_empty());
}

#[test]
fn rc_51() {
    assert_eq!(
        steps(&["John 6, no, John 5", "verse 3"]),
        vec![v(NONE), v(&["JHN 5:3"])]
    );
}

#[test]
fn rc_52() {
    let mut s = after("Revelation 22:1");
    assert!(d(&next(&mut s, "20:22")).is_empty());
}

#[test]
fn rc_53() {
    let mut s = after("Revelation 20:2");
    assert!(d(&next(&mut s, "50:1")).is_empty());
}

#[test]
fn rc_54() {
    for setup in ["John 3:16", "Mark 3:16"] {
        let mut s = after(setup);
        assert!(d(&next(&mut s, "Mark 30:1")).is_empty());
        assert!(d(&next(&mut s, "verse 5")).is_empty());
        assert_eq!(d(&next(&mut s, "3:5")), v(&["MRK 3:5"]), "after {setup}");
    }
}

#[test]
fn rc_55() {
    for cmd in ["chapter 30 verse 1", "chapter 30"] {
        let mut s = after("John 3:16");
        assert!(d(&next(&mut s, cmd)).is_empty());
        assert!(d(&next(&mut s, "verse 5")).is_empty());
        assert_eq!(d(&next(&mut s, "3:5")), v(&["JHN 3:5"]), "{cmd}");
    }
}

#[test]
fn rc_56() {
    let mut s = after("John 3:16");
    assert!(d(&next(&mut s, "Mark 3")).is_empty());
    assert!(d(&next(&mut s, "Luke 40:1")).is_empty());
    assert_eq!(d(&next(&mut s, "3:5")), v(&["LUK 3:5"]));
}

#[test]
fn rc_57() {
    assert!(one("22:20").is_empty());
    assert!(one("verse 5").is_empty());
    assert!(one("22 20.").is_empty());
}

#[test]
fn rc_60() {
    let mut s = after("John 3:16");
    assert_eq!(d(&s.at(89_999).say("verse 17")), v(&["JHN 3:17"]));
    assert!(d(&s.at(180_000).say("verse 18")).is_empty());
}

#[test]
fn rc_61() {
    assert_eq!(
        steps(&[
            "Revelation chapter 20 verse 2",
            "and the dragon was bound as john saw",
            "now verse 5 says"
        ]),
        vec![v(&["REV 20:2"]), v(NONE), v(&["REV 20:5"])]
    );
}

#[test]
fn rc_62() {
    let mut s = after("Revelation 20:2");
    assert!(d(&next(&mut s, "turn to chapter 22")).is_empty());
    assert_eq!(d(&next(&mut s, "verse 20")), v(&["REV 22:20"]));
}

#[test]
fn rc_63() {
    let mut s = after("John 3:16");
    assert!(d(&next(&mut s, "John")).is_empty());
    assert_eq!(d(&next(&mut s, "verse 17")), v(&["JHN 3:17"]));
}

#[test]
fn rc_64() {
    let mut s = Session::kjv();
    let mut all = d(&s.at(0).say("James chapter 5 reading from verse 17"));
    all.extend(d(&s.at(500).partial("James chapter")));
    all.extend(d(&s.at(1_000).say("verse 17")));
    assert_eq!(all, v(&["JAS 5:17"]));
    let e = s.detector.context().established.expect("context");
    assert_eq!((e.book, e.chapter), (59, Some(5)), "chapter not reset");
}

#[test]
fn rc_65() {
    let mut s = after("John 3:16");
    assert_eq!(
        d(&next(&mut s, "Turn to Mark in chapter 2 verse 5")),
        v(&["MRK 2:5"])
    );
    assert_eq!(d(&next(&mut s, "verse 6")), v(&["MRK 2:6"]));
    assert!(d(&next(&mut s, "Turn to Luke over at chapter 4 verse 2")).is_empty());
    assert_eq!(d(&next(&mut s, "verse 7")), v(&["MRK 2:7"]));
}

#[test]
fn rc_66() {
    let mut s = after("Psalm 23:1");
    assert_eq!(d(&next(&mut s, "Chapter 13, verse 4")), v(&["PSA 13:4"]));
}

#[test]
fn rc_67() {
    let mut s = after("Romans 8:28");
    assert!(d(&next(&mut s, "1 Corinthians 13")).is_empty());
    assert_eq!(d(&next(&mut s, "verse 4")), v(&["1CO 13:4"]));
}

#[test]
fn rc_68() {
    let mut s = after("Mark 4:1");
    assert!(d(&next(&mut s, "Romans, verse three")).is_empty());
    assert!(
        d(&next(&mut s, "verse three"))
            .iter()
            .all(|r| r != "ROM 4:3" && r != "ROM 1:3")
    );
}

#[test]
fn rc_69() {
    for setup in ["Revelation 20:2", "1 Kings 18:1"] {
        for text in [
            "the service starts at 10:30",
            "10:30 am tomorrow",
            "The meeting starts at 8:20 am",
        ] {
            let mut s = after(setup);
            assert!(d(&next(&mut s, text)).is_empty(), "{setup}: {text}");
        }
    }
}

#[test]
fn rc_70() {
    for text in [
        "There are 3 5 ways to explain this",
        "There were 12 disciples",
        "This is an ordinary sentence",
    ] {
        let mut s = after("1 Kings 18:1");
        assert!(d(&next(&mut s, text)).is_empty(), "{text}");
    }
}

#[test]
fn rc_80() {
    let mut s = after("1 Kings 18:1");
    for (at, text, fin) in [
        (1_000, "Obadiah", false),
        (2_000, "Obadiah was the governor", true),
        (53_000, "Look at verse 6, and Ahab said to Obadiah,", false),
        (
            54_000,
            "Look at verse 6, and Ahab said to Obadiah, go",
            true,
        ),
    ] {
        let ev = if fin {
            s.at(at).say(text)
        } else {
            s.at(at).partial(text)
        };
        assert!(
            direct(&ev).iter().all(|p| p.book == 11),
            "{text}: {:?}",
            d(&ev)
        );
        let r = s.detector.reading_position().expect("reading");
        assert_eq!((r.book, r.chapter), (11, 18), "{text}");
    }
}

#[test]
fn rc_81() {
    let mut s = after("1 Kings 18:1");
    assert!(d(&s.at(1_000).say("We have seen this many times")).is_empty());
    assert_eq!(d(&s.at(53_000).say("Verse 3")), v(&["1KI 18:3"]));
}

#[test]
fn rc_82() {
    for text in [
        "Obadiah was the governor, and we continue with verse 6",
        "James spoke about prayer, now read verse 3",
        "Titus travelled with Paul, now read verse 4",
        "We remember those times as we read verse 3",
    ] {
        let mut s = after("1 Kings 18:1");
        let ev = next(&mut s, text);
        assert!(
            direct(&ev).iter().all(|p| p.book == 11),
            "{text}: {:?}",
            d(&ev)
        );
    }
}

#[test]
fn rc_83() {
    for (text, want) in [
        ("Obadiah chapter one verse six", "OBA 1:6"),
        ("Titus 2:3", "TIT 2:3"),
        ("James chapter five verse seventeen", "JAS 5:17"),
        ("Isaiah 65:24", "ISA 65:24"),
    ] {
        let mut s = after("1 Kings 18:1");
        assert_eq!(d(&next(&mut s, text)), v(&[want]));
    }
}

#[test]
fn rc_84() {
    let mut s = after("1 Kings 18:1");
    assert!(d(&s.at(100_000).say("Obadiah")).is_empty());
    assert!(d(&s.at(101_000).say("verse 6")).is_empty());
}

#[test]
fn rc_85() {
    let got = steps(&["he hath given again that which is", "verse sixteen"]);
    assert!(
        got.iter().flatten().all(|r| !r.starts_with("ISA")),
        "{got:?}"
    );
}

#[test]
fn rc_86() {
    assert_eq!(
        one("our text this morning is Ephesians 2:8"),
        v(&["EPH 2:8"])
    );
}

#[test]
fn rc_87() {
    assert_eq!(
        books_mentioned("We're opening our bible to the book of Hebrews chapter 12."),
        vec![58]
    );
}

#[test]
fn rc_88() {
    for text in [
        "So am I",
        "good job everyone",
        "acts of kindness",
        "mark my words",
        "it was a revelation",
    ] {
        assert!(one(text).is_empty(), "{text}");
        let mut s = Session::kjv();
        s.at(0).say(text);
        assert!(
            d(&s.at(3_000).say("verse 3")).is_empty(),
            "{text} → verse 3"
        );
    }
}

#[test]
fn rc_89() {
    for minutes in [10_u64, 30, 60, 120] {
        let mut s = Session::kjv();
        for minute in 0..minutes {
            for (offset, text) in [
                (0, "1 Kings 18:1"),
                (1_000, "Obadiah"),
                (2_000, "verse 6"),
                (3_000, "We have seen this many times"),
                (20_000, "verse seven"),
                (40_000, "The meeting starts at 8:20 am"),
            ] {
                let ev = s.at(minute * 60_000 + offset).say(text);
                assert!(
                    direct(&ev).iter().all(|p| p.book == 11 && p.chapter == 18),
                    "{minutes}m {text}: {:?}",
                    d(&ev)
                );
                let r = s.detector.reading_position().expect("reading");
                assert_eq!((r.book, r.chapter), (11, 18));
                assert!(s.detector.history().count() <= 5);
                assert!(s.detector.reading_buffer_bytes() <= 8_192);
            }
        }
        assert_eq!(reading(&s), Some("1KI 18:7".into()), "{minutes} minutes");
    }
}

#[test]
fn rc_90() {
    let mut s = Session::kjv();
    let mut all = d(&s.at(0).partial("John chapter 20"));
    all.extend(d(&s.at(300).partial("John chapter 21 verse 15")));
    all.extend(d(&s.at(900).say("John chapter 21 verse 15")));
    assert_eq!(all, v(&["JHN 21:15"]));
}

#[test]
fn rc_91() {
    let mut s = Session::kjv();
    let first = d(&s.at(0).partial("Psalm 119 verse 10"));
    assert!(first.is_empty(), "held mid-number: {first:?}");
    let mut all = first;
    all.extend(d(&s.at(300).partial("Psalm 119 verse 105")));
    all.extend(d(&s.at(900).say("Psalm 119 verse 105")));
    assert_eq!(all, v(&["PSA 119:105"]));
}

#[test]
fn rc_92() {
    let mut s = Session::kjv();
    s.set_auto(true);
    let mut all = Vec::new();
    for t in [0, 100, 200] {
        all.extend(d(&s.at(t).partial("John 3:16")));
    }
    all.extend(d(&s.at(900).say("John 3:16")));
    assert_eq!(all, v(&["JHN 3:16"]));
    assert_eq!(s.live_changes.len(), 1, "one present");
}

#[test]
fn rc_93() {
    let mut s = Session::kjv();
    s.set_auto(true);
    assert_eq!(d(&s.at(0).partial("John 3:16")), v(&["JHN 3:16"]));
    let fin = s.at(800).say("John 3:18");
    assert_eq!(d(&fin), v(&["JHN 3:18"]));
    assert!(fin.iter().any(|e| matches!(e.event, DetectionEvent::Withdrawn { passage } if fmt_ref(&passage) == "JHN 3:16")));
    assert_eq!(
        s.core.live_passage().map(|p| fmt_ref(&p)),
        Some("JHN 3:18".into())
    );
}

#[test]
fn rc_94() {
    let mut s = Session::kjv();
    s.set_auto(true);
    assert_eq!(d(&s.at(0).say("John 3:16")), v(&["JHN 3:16"]));
    assert_eq!(d(&s.at(1_500).say("John 3:17")), v(&["JHN 3:17"]));
    assert_eq!(s.live_changes.len(), 2);
    assert_eq!(
        s.core.live_passage().map(|p| fmt_ref(&p)),
        Some("JHN 3:17".into())
    );
}

#[test]
fn rc_95() {
    for text in [
        "one, two, three, four, five",
        "Three things I want you to see",
    ] {
        let mut s = after("John 3:16");
        let ev = next(&mut s, text);
        assert!(ev.is_empty(), "{text}: {ev:?}");
        assert_eq!(reading(&s), Some("JHN 3:16".into()));
    }
}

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

fn voice() -> Session {
    Session::new(
        "KJV",
        &["KJV", "NIV", "NKJV", "AMP", "MSG", "SPARV", "HCSB", "NRSV"],
        |s| s.voice_translation = true,
    )
}

fn switches(ev: &[Emitted]) -> Vec<String> {
    ev.iter()
        .filter_map(|e| {
            if let DetectionEvent::TranslationSwitch { code } = &e.event {
                Some(code.to_string())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn rc_120() {
    for (text, code) in [
        ("give me niv", "NIV"),
        ("read in niv", "NIV"),
        ("switch to niv", "NIV"),
        ("can i have it in amplified", "AMP"),
        ("read john 3:16 in niv", "NIV"),
        ("show me the message", "MSG"),
        ("switch to message", "MSG"),
        ("read in reina valera", "SPARV"),
        ("could you show me that verse in the niv translation", "NIV"),
    ] {
        let mut s = voice();
        assert_eq!(switches(&s.at(0).say(text)), v(&[code]), "{text}");
    }
}

#[test]
fn rc_121() {
    for text in [
        "God sent a message to his people",
        "cast the net",
        "plug in the amp",
        "the good news is",
        "in the message this morning",
        "our spanish service",
        "french toast",
    ] {
        let mut s = voice();
        assert!(switches(&s.at(0).say(text)).is_empty(), "{text}");
    }
}

#[test]
fn rc_122() {
    for text in [
        "genesis 3 verse 16",
        "the weather is nice",
        "tell me about the bible",
    ] {
        let mut s = voice();
        assert!(switches(&s.at(0).say(text)).is_empty(), "{text}");
    }
}

#[test]
fn rc_123() {
    let mut s = voice();
    assert_eq!(switches(&s.at(0).say("NIV.")), v(&["NIV"]));
    let mut s = voice();
    assert!(s.at(0).partial("switch to niv").is_empty());
    assert_eq!(switches(&s.at(500).say("switch to niv")), v(&["NIV"]));
}

#[test]
fn rc_124() {
    let mut s = voice();
    let ev = s.at(0).say("switch to NASB");
    assert!(switches(&ev).is_empty());
    assert!(ev.iter().any(
        |e| matches!(&e.event, DetectionEvent::TranslationUnavailable { name } if name == "NASB")
    ));
}

#[test]
fn rc_125() {
    for (text, code) in [
        ("new king james version", "NKJV"),
        ("holman christian standard", "HCSB"),
        ("new revised standard", "NRSV"),
    ] {
        let mut s = voice();
        assert_eq!(switches(&s.at(0).say(text)), v(&[code]), "{text}");
    }
}

#[test]
fn rc_130() {
    let mut s = after("John 3:16");
    let ev = s.at(5_000).say("can you show me the last verse");
    assert_eq!(d(&ev), v(&["JHN 3:16"]));
    assert!(ev.iter().any(
        |e| matches!(&e.event, DetectionEvent::Direct(c) if (c.confidence - 0.92).abs() < 1e-6)
    ));
}

#[test]
fn rc_131() {
    let mut s = Session::kjv();
    assert!(d(&s.at(0).say("go back to that verse")).is_empty());
}

fn paras(ev: &[Emitted]) -> Vec<(String, Reason)> {
    paraphrases(ev)
        .iter()
        .map(|(r, why)| (fmt_ref(&rhema_core::Passage::verse(*r)), *why))
        .collect()
}

#[test]
fn rc_140() {
    let mut s = Session::kjv();
    s.set_auto(true);
    let ev = s.at(0).say("the lord is my shepherd I shall not want");
    let p = paras(&ev);
    assert_eq!(
        p.first().map(|(r, _)| r.as_str()),
        Some("PSA 23:1"),
        "{p:?}"
    );
    assert!(matches!(p[0].1, Reason::ExactVerse | Reason::Phrase { .. }));
    assert!(
        ev.iter().all(|e| e.core_input(s.core.live.rev).is_none()),
        "never auto"
    );
    assert!(s.core.live_passage().is_none());
    assert!(
        ev.iter()
            .all(|e| !matches!(&e.event, DetectionEvent::Paraphrase(c) if c.confidence > 0.79))
    );
}

#[test]
fn rc_141() {
    let mut s = Session::kjv();
    let out = s
        .detector
        .handle(rhema_detect::Input::Transcript(rhema_detect::Transcript {
            session: Default::default(),
            run: Default::default(),
            utterance: 1,
            seq: 0,
            text: "Revelation chapter 3 verse 4".into(),
            is_final: true,
        }));
    assert_eq!(d(&out.events), v(&["REV 3:4"]));
    assert!(
        out.paraphrase.is_none(),
        "no paraphrase search after a direct hit"
    );
}

#[test]
fn rc_142() {
    let p = paras(&Session::kjv().at(0).say("thou shalt not kill"));
    assert!(
        matches!(
            p.first().map(|(r, _)| r.as_str()),
            Some("EXO 20:13" | "DEU 5:17")
        ),
        "{p:?}"
    );
    let p = paras(
        &Session::kjv()
            .at(0)
            .say("all have sinned and come short of the glory of God"),
    );
    assert_eq!(
        p.first().map(|(r, _)| r.as_str()),
        Some("ROM 3:23"),
        "{p:?}"
    );
}

#[test]
fn rc_143() {
    let p = paras(&Session::kjv().at(0).say("Jesus wept"));
    assert_eq!(
        p.first(),
        Some(&("JHN 11:35".to_owned(), Reason::ExactVerse))
    );
}

#[test]
fn rc_144() {
    let p = paras(
        &Session::kjv()
            .at(0)
            .say("we are going to have a good time this morning"),
    );
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn rc_145() {
    let bible = FixtureBible::new();
    let kjv = TranslationCode::new("KJV").unwrap();
    let john = PassageRef {
        book: 43,
        chapter: 3,
        verse: 16,
    };
    let good = FixtureSearch::new(&bible).with_vectors(move |_| {
        vec![VectorHit {
            verse: john,
            cosine: 0.99,
        }]
    });
    assert!(paraphrase::self_check(&good, &bible, &kjv).unwrap() >= 0.98);
    let wrong = FixtureSearch::new(&bible).with_vectors(|_| {
        vec![VectorHit {
            verse: PassageRef {
                book: 1,
                chapter: 1,
                verse: 1,
            },
            cosine: 0.99,
        }]
    });
    assert!(paraphrase::self_check(&wrong, &bible, &kjv).is_err());
    let none = FixtureSearch::new(&bible);
    assert!(
        paraphrase::self_check(&none, &bible, &kjv).is_err(),
        "no model → vector search disabled"
    );
}

#[test]
fn refs_parse() {
    assert!(parse_ref("JHN 3:16").is_some());
}
