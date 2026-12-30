//! Voice commands (RC-120…131).

use super::*;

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
