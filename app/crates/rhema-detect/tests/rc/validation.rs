//! Verse existence, corrections and withdrawals (RC-40…57).

use super::*;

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
