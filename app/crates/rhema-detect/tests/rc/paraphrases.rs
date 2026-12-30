//! Paraphrase search (RC-140…145).

use super::*;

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
        ev.iter().all(|e| e.core_input(s.core.seen()).is_none()),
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
