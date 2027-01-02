//! Export/import round trips, the planted-secret check (A20), validation and staged restore (A23).

use std::fs;
use std::path::Path;

use rhema_core::TranslationCode;
use rhema_store::atomic::write_json_document;
use rhema_store::documents::{
    Document, ImportError, PreferencesDocument, ThemesDocument, parse_document, read_document_file,
};
use rhema_store::journal::{EventKind, JOURNAL_FILE, Journal, NewSession, Segment};
use rhema_store::profile::{OpenOutcome, PROFILE_FILE, Profile};
use rhema_store::restore::{self, Preconditions, RestoreError};
use rhema_store::sections::{Section, SettingsSection, ThemesSection};
use serde_json::{Map, Value, json};

const PLANTED: &str = "dg-SECRET";

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

fn codes(c: &[&str]) -> Vec<TranslationCode> {
    c.iter().map(|x| TranslationCode::new(x).unwrap()).collect()
}

const OK: Preconditions = Preconditions {
    transcription_stopped: true,
    live_off: true,
    designer_closed: true,
};

/// A profile with secrets and machine-local data planted everywhere a careless export could pick them up.
fn seeded_profile(dir: &Path) -> Profile {
    let OpenOutcome::Created(mut p) = Profile::open(&dir.join(PROFILE_FILE)) else {
        panic!()
    };
    p.write(
        0,
        vec![
            (
                Section::Settings,
                obj(json!({
                    "gain_db": 4.0, "auto_live": true, "confidence_threshold": 0.9, "custom_keyterms": ["Ebenezer"],
                    "device": {"name": format!("{PLANTED} USB mic"), "key": format!("{PLANTED}-device-key"), "confirmed": true},
                    "deepgram_api_key": PLANTED, "proxy": {"password": PLANTED}, "future_setting": {"keep": true}
                })),
            ),
            (
                Section::Bible,
                obj(json!({
                    "translation_selection": {"version": 1, "primary": "ESV", "secondary": "KJV"},
                    "book_display_overrides": [{"translation_code": "KJV", "book_number": 66, "label": "Revelation of John"}]
                })),
            ),
            (Section::Outputs, obj(json!({"assignments": [{"id": "main", "monitor": format!("{PLANTED}-monitor"), "ndi_name": format!("{PLANTED} NDI")}]}))),
            (Section::Themes, obj(json!({"custom": [{"id": "t-1", "name": "Vespers", "builtin": false}], "active_theme_id": "t-1"}))),
            (Section::Network, obj(json!({"http_port": 8080, "token": PLANTED}))),
            (Section::Onboarding, obj(json!({"complete": true}))),
        ],
    )
    .unwrap();
    p
}

fn assert_clean(bytes: &[u8], what: &str) {
    let text = std::str::from_utf8(bytes).unwrap();
    assert!(
        !text.contains(PLANTED),
        "{what} contains the planted secret:\n{text}"
    );
    for key in [
        "\"device\"",
        "\"onboarding\"",
        "\"outputs\"",
        "\"token\"",
        "\"password\"",
        "row_id",
        "\"partial\"",
    ] {
        assert!(!text.contains(key), "{what} contains {key}");
    }
}

#[test]
fn exports_never_contain_secrets_or_machine_ids() {
    let dir = tempfile::tempdir().unwrap();
    let p = seeded_profile(dir.path());
    let snap = p.read().unwrap();
    let prefs = PreferencesDocument::from_profile(&snap, "1.0.0", "2026-12-27T11:14:03Z").unwrap();
    assert_clean(&prefs.to_json().unwrap(), "rhema.preferences");
    let themes = ThemesDocument::from_profile(&snap, "1.0.0", "2026-12-27T11:14:03Z").unwrap();
    assert_clean(&themes.to_json().unwrap(), "rhema.themes");

    let mut j = Journal::open(&dir.path().join(JOURNAL_FILE)).unwrap();
    let s = NewSession::now(Some("Sunday".into()), "1.0.0");
    j.start_session(&s).unwrap();
    j.append_segment(
        &s.id,
        &Segment {
            audio_start_ms: Some(0),
            audio_end_ms: None,
            wall_at: "2026-12-27T09:00:00Z".into(),
            text: "grace and peace".into(),
            confidence: None,
        },
    )
    .unwrap();
    let c = j.load(&s.id).unwrap();
    assert_clean(
        &c.to_document("1.0.0", "2026-12-27T11:14:03Z")
            .to_json()
            .unwrap(),
        "rhema.session",
    );
    assert!(!c.to_txt(std::time::SystemTime::now(), 0).contains(PLANTED));
}

#[test]
fn preferences_session_and_themes_round_trip_through_files() {
    let dir = tempfile::tempdir().unwrap();
    let p = seeded_profile(dir.path());
    let snap = p.read().unwrap();

    let prefs = PreferencesDocument::from_profile(&snap, "1.0.0", "2026-12-27T11:14:03Z").unwrap();
    let path = dir.path().join("prefs.json");
    write_json_document(&path, &prefs.to_json().unwrap()).unwrap();
    assert_eq!(
        read_document_file(&path).unwrap(),
        Document::Preferences(Box::new(prefs.clone()))
    );
    assert_eq!(prefs.preferences.translation.primary.as_str(), "ESV");
    assert_eq!(prefs.preferences.detection.confidence_threshold, 0.9);
    assert_eq!(
        prefs.preferences.transcription.custom_keyterms,
        vec!["Ebenezer".to_owned()]
    );

    let themes = ThemesDocument::from_profile(&snap, "1.0.0", "2026-12-27T11:14:03Z").unwrap();
    let tpath = dir.path().join("themes.json");
    write_json_document(&tpath, &themes.to_json().unwrap()).unwrap();
    assert_eq!(
        read_document_file(&tpath).unwrap(),
        Document::Themes(themes)
    );

    let mut j = Journal::open(&dir.path().join(JOURNAL_FILE)).unwrap();
    let s = NewSession::now(Some("Sunday service".into()), "1.0.0");
    j.start_session(&s).unwrap();
    j.append_segment(
        &s.id,
        &Segment {
            audio_start_ms: Some(12_000),
            audio_end_ms: Some(13_000),
            wall_at: "2026-12-27T09:00:12Z".into(),
            text: "John three sixteen".into(),
            confidence: Some(0.97),
        },
    )
    .unwrap();
    j.append_event(
        &s.id,
        EventKind::DetectionsSnapshot,
        "2026-12-27T09:00:13Z",
        &json!([{"ref": {"translation":"KJV","book":43,"chapter":3,"verse":16}, "text": "For God so loved", "score_kind": "reference", "score": 0.94, "detected_at": "2026-12-27T09:00:13Z", "transcript_seq": 1}]),
    )
    .unwrap();
    j.append_event(
        &s.id,
        EventKind::SuggestionsSnapshot,
        "2026-12-27T09:00:14Z",
        &json!([{"ref": {"translation":"KJV","book":43,"chapter":3,"verse":17}, "text": "For God sent not", "score_kind": "fts_rank", "score": -7.2, "first_seen_at": "2026-12-27T09:00:14Z", "last_seen_at": "2026-12-27T09:00:20Z"}]),
    )
    .unwrap();
    let doc = j
        .load(&s.id)
        .unwrap()
        .to_document("1.0.0", "2026-12-27T11:14:03Z");
    let spath = dir.path().join("session.json");
    write_json_document(&spath, &doc.to_json().unwrap()).unwrap();
    let back = rhema_store::documents::open_session_reference(&spath).unwrap();
    assert_eq!(back, doc);
    assert_eq!(back.detections[0].score, Some(0.94));
    assert!(matches!(
        rhema_store::documents::open_session_reference(&path),
        Err(ImportError::WrongKind { .. })
    ));
}

#[test]
fn import_validates_before_anything_is_shown() {
    let base = json!({
        "kind": "rhema.preferences", "version": 1, "app_version": "1.0.0", "created_at": "x", "evil_top": 1,
        "preferences": {
            "translation": {"primary": "ESV", "secondary": null, "evil_nested": true},
            "detection": {"auto_live": false, "follow_detections": false, "confidence_threshold": 0.8, "cooldown_ms": 2500,
                          "suggestion_capacity": 25, "suggestion_retention_ms": 60000, "api_key": "dg-SECRET"},
            "audio": {"gain_db": 0, "channel_mode": "auto", "auto_switch": true},
            "transcription": {"provider": "deepgram", "language": "en", "custom_keyterms": []},
            "custom_themes": []
        }
    });
    // Unknown fields are stripped at every level.
    let Document::Preferences(d) = parse_document(&base.to_string()).unwrap() else {
        panic!()
    };
    let again = String::from_utf8(d.to_json().unwrap()).unwrap();
    for gone in ["evil_top", "evil_nested", "api_key", "dg-SECRET"] {
        assert!(!again.contains(gone), "{gone} survived");
    }

    let mut newer = base.clone();
    newer["version"] = json!(2);
    let e = parse_document(&newer.to_string()).unwrap_err();
    assert!(matches!(e, ImportError::NewerVersion(2)));
    assert_eq!(e.to_string(), "Made by a newer Rhema (document version 2)");

    let mut same = base.clone();
    same["preferences"]["translation"]["secondary"] = json!("ESV");
    assert!(matches!(
        parse_document(&same.to_string()),
        Err(ImportError::Bounds(_))
    ));

    let mut bad_threshold = base.clone();
    bad_threshold["preferences"]["detection"]["confidence_threshold"] = json!(3.0);
    assert!(parse_document(&bad_threshold.to_string()).is_err());

    let huge = base
        .to_string()
        .replace("\"gain_db\":0", "\"gain_db\":1e400");
    assert!(huge.contains("1e400"));
    assert!(
        matches!(parse_document(&huge), Err(ImportError::Malformed(_))),
        "non-finite rejected"
    );

    assert!(matches!(
        parse_document(r#"{"kind":"rhema.backdoor","version":1}"#),
        Err(ImportError::Malformed(_))
    ));
    assert!(matches!(
        parse_document("[]"),
        Err(ImportError::Malformed(_))
    ));

    let session = |detections: usize, book: u8| {
        json!({
            "kind": "rhema.session", "version": 1, "app_version": "1", "created_at": "x",
            "session": {"id": "s", "title": null, "started_at": "x", "ended_at": null},
            "detections": (0..detections).map(|_| json!({"ref": {"translation":"KJV","book":book,"chapter":1,"verse":1}, "text": "t",
                "score_kind": "unknown", "score": null, "detected_at": "x"})).collect::<Vec<_>>()
        })
        .to_string()
    };
    assert!(parse_document(&session(3, 43)).is_ok());
    assert!(matches!(
        parse_document(&session(1001, 43)),
        Err(ImportError::Bounds(_))
    ));
    assert!(
        matches!(parse_document(&session(1, 67)), Err(ImportError::Bounds(_))),
        "book 67 is not canonical"
    );

    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.json");
    fs::write(&big, vec![b' '; 64 * 1024 * 1024 + 1]).unwrap();
    assert!(matches!(
        read_document_file(&big),
        Err(ImportError::Read(_))
    ));
}

fn prefs_doc(primary: &str, secondary: Option<&str>, themes: usize) -> PreferencesDocument {
    let v = json!({
        "kind": "rhema.preferences", "version": 1, "app_version": "1.0.0", "created_at": "x",
        "preferences": {
            "translation": {"primary": primary, "secondary": secondary},
            "book_display_overrides": [{"translation_code": "ESV", "book_number": 19, "label": "Psalms"}],
            "detection": {"auto_live": false, "follow_detections": true, "confidence_threshold": 0.7, "cooldown_ms": 1000,
                          "suggestion_capacity": 10, "suggestion_retention_ms": 30000},
            "audio": {"gain_db": -6, "channel_mode": "left", "auto_switch": false},
            "transcription": {"provider": "deepgram", "language": "yo", "custom_keyterms": ["Olorun"]},
            "custom_themes": (0..themes).map(|i| json!({"id": format!("doc-{i}"), "name": format!("Imported {i}")})).collect::<Vec<_>>()
        }
    });
    match parse_document(&v.to_string()).unwrap() {
        Document::Preferences(d) => *d,
        _ => unreachable!(),
    }
}

#[test]
fn staged_restore_requires_a_pick_and_cancel_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = seeded_profile(dir.path());
    let rev = p.revision().unwrap();
    let installed = codes(&["KJV", "ESV", "NIV"]);

    // A23: primary not installed → a pick is required; Apply without one changes nothing.
    let staged = restore::stage(prefs_doc("NASB", Some("BSRK"), 2), &installed);
    assert!(staged.needs_pick());
    assert!(!staged.primary.available);
    assert!(!staged.secondary.available);
    assert!(matches!(
        staged.clone().apply(&mut p, rev, OK),
        Err(RestoreError::PrimaryUnmapped(_))
    ));
    assert_eq!(p.revision().unwrap(), rev);
    drop(staged); // Cancel
    assert_eq!(p.revision().unwrap(), rev);

    let mut staged = restore::stage(prefs_doc("NASB", Some("BSRK"), 2), &installed);
    assert!(matches!(
        staged.pick_primary(TranslationCode::new("AMP").unwrap()),
        Err(RestoreError::NotInstalled(_))
    ));
    staged
        .pick_primary(TranslationCode::new("NIV").unwrap())
        .unwrap();
    assert!(!staged.needs_pick());
    let blocked = Preconditions {
        live_off: false,
        ..OK
    };
    assert!(matches!(
        staged.clone().apply(&mut p, rev, blocked),
        Err(RestoreError::Precondition("Go off air first"))
    ));
    assert_eq!(p.revision().unwrap(), rev);

    let ack = staged.apply(&mut p, rev, OK).unwrap();
    assert_eq!(ack.revision, rev + 1, "one transaction");
    let snap = p.read().unwrap();
    let s: SettingsSection = snap.typed(Section::Settings).unwrap();
    assert_eq!(
        (s.gain_db, s.channel_mode.as_str(), s.language.as_str()),
        (-6.0, "left", "yo")
    );
    assert_eq!(
        s.device.as_ref().unwrap().key.as_deref(),
        Some("dg-SECRET-device-key"),
        "mic kept"
    );
    assert_eq!(
        s.extra["future_setting"],
        json!({"keep": true}),
        "unknown local fields kept"
    );
    let b = snap.get(Section::Bible).unwrap();
    assert_eq!(
        b["translation_selection"],
        json!({"version": 1, "primary": "NIV", "secondary": null})
    );
    let t: ThemesSection = snap.typed(Section::Themes).unwrap();
    assert_eq!(t.custom.len(), 3, "appended, not replaced");
    assert_eq!(
        t.active_theme_id.as_deref(),
        Some("t-1"),
        "active theme kept"
    );
    let ids: Vec<&str> = t.custom.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert!(
        !ids.contains(&"doc-0") && !ids.contains(&"doc-1"),
        "fresh ids: {ids:?}"
    );
    assert!(
        snap.get(Section::Outputs).unwrap()["assignments"].is_array(),
        "outputs untouched"
    );

    // A stale revision is refused.
    let staged = restore::stage(prefs_doc("ESV", None, 0), &installed);
    assert!(matches!(
        staged.apply(&mut p, rev, OK),
        Err(RestoreError::Profile(_))
    ));
}

#[test]
fn theme_import_appends_copies_up_to_1000() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = seeded_profile(dir.path());
    let rev = p.revision().unwrap();
    let incoming: Vec<Map<String, Value>> = (0..3)
        .map(|i| obj(json!({"id": "same", "name": format!("T{i}")})))
        .collect();
    restore::import_themes(&mut p, rev, &incoming).unwrap();
    let t: ThemesSection = p.read().unwrap().typed(Section::Themes).unwrap();
    assert_eq!(t.custom.len(), 4);
    let many: Vec<Map<String, Value>> = (0..997)
        .map(|i| obj(json!({"name": format!("M{i}")})))
        .collect();
    assert!(matches!(
        restore::import_themes(&mut p, rev + 1, &many),
        Err(RestoreError::TooManyThemes)
    ));
    assert_eq!(p.revision().unwrap(), rev + 1);
}
