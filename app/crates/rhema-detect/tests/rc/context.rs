//! Chapter and verse context (RC-60…70).

use super::*;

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

/// Deepgram ends a phrase wherever the speaker breathes (DET-43b).
#[test]
fn a_reference_cut_in_two_is_heard_whole() {
    // The book, then its chapter: not that chapter of the book before.
    let cut = ["Acts chapter 4 verse 33", "Look at Hebrews", "chapter 11. We're reading from verse 4. Hebrews", "chapter 11 verse 4"];
    assert_eq!(steps(&cut), vec![v(&["ACT 4:33"]), v(NONE), v(&["HEB 11:4"]), v(&["HEB 11:4"])]);
    // The tens of a chapter, then its last digit.
    let cut = ["Romans 14:23", "2nd Samuel chapter 20", "4, our offering.", "verse 24"];
    assert_eq!(steps(&cut), vec![v(&["ROM 14:23"]), v(NONE), v(NONE), v(&["2SA 24:24"])]);
}

#[test]
fn only_what_goes_on_is_joined() {
    // A sentence that ended, a name with other words after it, and a chapter that does not exist.
    assert_eq!(steps(&["Acts 4:33", "I spoke to John.", "chapter 5 verse 1"])[2], v(NONE));
    assert_eq!(steps(&["Acts 4:33", "I spoke to John", "and verse 34 says"])[2], v(&["ACT 4:34"]));
    assert_eq!(steps(&["John chapter 20", "4 things to see", "verse 5"])[2], v(&["JHN 20:5"]));
    assert_eq!(steps(&["John chapter 20", "4.", "verse 5"])[1], v(&["JHN 20:4"]));
    // Too long after.
    let mut s = after("Acts 4:33");
    next(&mut s, "Look at Hebrews");
    assert!(d(&s.at(60_000).say("chapter 11 verse 4")).iter().all(|r| r != "HEB 11:4"));
}
