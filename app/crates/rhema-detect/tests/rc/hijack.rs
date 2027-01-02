//! Context hijacks (#175) and partial results (RC-80…95).

use super::*;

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

/// Coming back to a passage with the chapter said first must leave the book read in between.
#[test]
fn rc_96() {
    for back in [
        "Come back to chapter 18 of 1st Kings",
        "Now chapter 18 in the book of 1 Kings",
        "Back to chapter eighteen, of First Kings.",
    ] {
        let mut s = after("Matthew 6:24");
        assert!(d(&next(&mut s, back)).is_empty(), "{back}");
        assert_eq!(
            d(&next(&mut s, "reading here from verse 22")),
            v(&["1KI 18:22"]),
            "{back}"
        );
        // Long after the return, a verse alone still belongs to it.
        let t = s.clock.now_ms() + 60_000;
        assert_eq!(d(&s.at(t).say("look at verse 30")), v(&["1KI 18:30"]));
    }
    for (text, want) in [
        ("chapter 18 of 1 Kings, verse 22", "1KI 18:22"),
        ("chapter 18 of 1 Kings and verse 22", "1KI 18:22"),
        ("chapter 18 verse 22 of 1 Kings", "1KI 18:22"),
        ("verse 22 of chapter 18 of 1 Kings", "1KI 18:22"),
        ("verses 22 to 24 of chapter 18 of 1 Kings", "1KI 18:22-24"),
    ] {
        let mut s = after("Matthew 6:24");
        assert_eq!(d(&next(&mut s, text)), v(&[want]), "{text}");
    }
}

/// A chapter said before a book that has its own chapter stays where it was.
#[test]
fn rc_97() {
    assert_eq!(
        one("We left chapter 2, in Mark 5 verse 3 he says"),
        v(&["MRK 5:3"])
    );
    let mut s = after("Romans 8:28");
    assert_eq!(d(&next(&mut s, "verse 5 of chapter 9")), v(&["ROM 9:5"]));
}

/// Counting aloud reaches us number by number; the first two are not a chapter and verse.
#[test]
fn rc_98() {
    let mut s = after("1 Thessalonians 5:24");
    let mut all = d(&partial_next(&mut s, "1 2"));
    all.extend(d(&partial_next(&mut s, "1 2 3")));
    all.extend(d(&next(&mut s, "1 2 3 go.")));
    assert!(all.is_empty(), "{all:?}");
    // A real correction still lands when the sentence ends.
    let mut s = after("Revelation 20:2");
    assert!(d(&partial_next(&mut s, "22 20")).is_empty());
    assert_eq!(d(&next(&mut s, "22 20.")), v(&["REV 22:20"]));
}

/// Speech-to-text cuts "verse six" in two; the number that opens the next result finishes it.
#[test]
fn rc_99() {
    for (first, then, want) in [
        (
            "feeding them. Look at verse",
            "six. And he said go",
            "1KI 18:6",
        ),
        ("Look at verse", "31, and he took 12 stones", "1KI 18:31"),
        (
            "we are reading from verse",
            "31 and he took 12 stones",
            "1KI 18:31",
        ),
        ("we read verses", "31 to 33", "1KI 18:31-33"),
    ] {
        let mut s = after("1 Kings 18:3");
        let t = s.clock.now_ms() + 60_000;
        assert!(d(&s.at(t).say(first)).is_empty(), "{first}");
        assert_eq!(d(&next(&mut s, then)), v(&[want]), "{first} | {then}");
    }
    // Shown on the first partial that holds it, and once.
    let mut s = after("1 Kings 18:3");
    next(&mut s, "Look at verse");
    assert_eq!(d(&partial_next(&mut s, "six. And he")), v(&["1KI 18:6"]));
    assert!(d(&next(&mut s, "six. And he said go")).is_empty());
    // Talk about a verse, a finished sentence, a pause, a sentence between, or no context.
    for first in [
        "I love that verse",
        "in this verse",
        "Look at the next verse",
        "read verse.",
    ] {
        let mut s = after("1 Kings 18:3");
        next(&mut s, first);
        assert!(d(&next(&mut s, "3 things stand out")).is_empty(), "{first}");
    }
    let mut s = after("1 Kings 18:3");
    next(&mut s, "Look at verse");
    let t = s.clock.now_ms() + 11_000;
    assert!(d(&s.at(t).say("6 men came")).is_empty());
    let mut s = after("1 Kings 18:3");
    next(&mut s, "Look at verse");
    next(&mut s, "are you there");
    assert!(d(&next(&mut s, "6 men came")).is_empty());
    assert!(steps(&["Look at verse", "6 men came"]).concat().is_empty());
    // A numbered book is still a book.
    let mut s = after("1 Kings 18:3");
    next(&mut s, "Look at verse");
    assert_eq!(d(&next(&mut s, "1 Peter 2:3")), v(&["1PE 2:3"]));
    // So is a chapter that brings its own verse.
    let mut s = after("1 Kings 18:3");
    next(&mut s, "Look at verse");
    assert_eq!(d(&next(&mut s, "19 verse 4")), v(&["1KI 19:4"]));
}
