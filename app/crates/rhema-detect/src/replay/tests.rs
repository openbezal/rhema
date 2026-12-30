use super::*;

#[test]
fn refs_round_trip() {
    let p = parse_ref("ROM 8:28-30").unwrap();
    assert_eq!(fmt_ref(&p), "ROM 8:28-30");
    assert_eq!(parse_ref("1KI 18:6").unwrap().book, 11);
    assert!(parse_ref("XXX 1:1").is_none());
}

#[test]
fn formats_parse() {
    let e: Event = serde_json::from_str(
        r#"{ "t_ms": 1000, "kind": "partial", "utt": 7, "seq": 3, "text": "Obadiah" }"#,
    )
    .unwrap();
    assert_eq!(e.t_ms(), 1000);
    let e: Event = serde_json::from_str(r#"{ "t_ms": 60000, "kind": "operator", "action": "present", "ref": "1KI 18:6", "translation": "KJV" }"#).unwrap();
    assert!(matches!(
        e,
        Event::Operator {
            reference: Some(_),
            ..
        }
    ));
    let x: Expect = serde_json::from_str(
        r#"{ "after": "utt:7", "list": "direct", "must_not": [{ "book": "OBA" }] }"#,
    )
    .unwrap();
    assert_eq!(x.must_not.len(), 1);
    let x: Expect =
        serde_json::from_str(r#"{ "window_ms": [0, 54000], "live_changes": { "max": 1 } }"#)
            .unwrap();
    assert_eq!(x.live_changes, Some(Max { max: 1 }));
}

fn case(events: &[&str], expect: &[&str]) -> Case {
    Case {
        meta: Meta {
            format: FORMAT.to_owned(),
            name: "t".to_owned(),
            language: en(),
            primary_translation: "KJV".to_owned(),
            installed: vec!["KJV".to_owned()],
            settings: MetaSettings {
                auto: true,
                ..MetaSettings::default()
            },
            source: String::new(),
            duration_ms: 0,
        },
        events: events
            .iter()
            .map(|e| serde_json::from_str(e).unwrap())
            .collect(),
        expect: expect
            .iter()
            .map(|e| serde_json::from_str(e).unwrap())
            .collect(),
    }
}

const JOHN: &str = r#"{ "t_ms": 1000, "kind": "final", "utt": 1, "text": "John 3:16" }"#;

#[test]
fn a_guard_that_cannot_match_fails_instead_of_passing() {
    // A typo in a must_not pattern used to make the guard pass forever.
    for guard in [r#"{ "book": "OBD" }"#, r#""JHN 3.16""#, r#""JOHN 3:16""#] {
        let line = format!(r#"{{ "after": "utt:1", "must_not": [{guard}] }}"#);
        let r = run_case(&case(&[JOHN], &[&line]));
        assert!(!r.passed(), "{guard} passed");
    }
    let r = run_case(&case(&[JOHN], &[r#"{ "must_not": [{ "book": "JHN" }] }"#]));
    assert!(!r.passed());
    let r = run_case(&case(&[JOHN], &[r#"{ "must_not": [{ "book": "OBA" }] }"#]));
    assert!(r.passed(), "{:?}", r.failures);
}

#[test]
fn misspelt_expectation_keys_are_rejected() {
    assert!(
        serde_json::from_str::<Expect>(r#"{ "after": "utt:1", "must_no": ["JHN 3:16"] }"#).is_err()
    );
    assert!(
        serde_json::from_str::<Expect>(r#"{ "at_end": true, "live_change": { "max": 0 } }"#)
            .is_err()
    );
}

#[test]
fn live_changes_without_a_window_covers_the_whole_replay() {
    let r = run_case(&case(&[JOHN], &[r#"{ "live_changes": { "max": 0 } }"#]));
    assert!(!r.passed(), "Live changed once; max 0 must fail");
    let r = run_case(&case(&[JOHN], &[r#"{ "live_changes": { "max": 1 } }"#]));
    assert!(r.passed(), "{:?}", r.failures);
}

#[test]
fn invalid_cases_fail_without_panicking() {
    let mut c = case(&[JOHN], &[]);
    c.meta.primary_translation = "Por Livre".to_owned();
    assert!(!run_case(&c).passed());
    let c = case(
        &[r#"{ "t_ms": 1, "kind": "operator", "action": "presnt", "ref": "JHN 3:16" }"#],
        &[],
    );
    assert!(!run_case(&c).passed());
    let c = case(
        &[r#"{ "t_ms": 1, "kind": "operator", "action": "present", "ref": "John 3:16" }"#],
        &[],
    );
    assert!(!run_case(&c).passed());
}
