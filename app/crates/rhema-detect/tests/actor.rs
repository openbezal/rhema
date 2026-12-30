//! Actor-level requirements not tied to one RC case: revisions, reset, partial isolation,
//! verified text, thresholds.

use std::sync::Arc;

use rhema_core::{SessionRev, TranslationCode};
use rhema_detect::replay::{Session, direct, fmt_ref};
use rhema_detect::testing::FixtureBible;
use rhema_detect::{DetectionEvent, Detector, Input, ManualClock, RunId, Settings, Transcript};

fn detector(primary: &str, installed: &[&str]) -> (Detector, ManualClock) {
    let clock = ManualClock::new();
    let bible = Arc::new(FixtureBible::with_installed(installed));
    let d = Detector::new(
        bible,
        Arc::new(clock.clone()),
        Settings::new(TranslationCode::new(primary).unwrap()),
    );
    (d, clock)
}

fn t(session: u64, run: u64, utt: u64, text: &str, is_final: bool) -> Input {
    Input::Transcript(Transcript {
        session: SessionRev(session),
        run: RunId(run),
        utterance: utt,
        seq: 0,
        text: text.into(),
        is_final,
    })
}

fn refs(out: &rhema_detect::Output) -> Vec<String> {
    direct(&out.events).iter().map(fmt_ref).collect()
}

#[test]
fn det_02_stale_session_and_run_are_dropped() {
    let (mut d, clock) = detector("KJV", &["KJV"]);
    d.handle(Input::Reset {
        session: SessionRev(2),
    });
    assert!(
        refs(&d.handle(t(1, 0, 1, "John 3:16", true))).is_empty(),
        "older session"
    );
    d.handle(Input::RunStarted { run: RunId(3) });
    assert!(
        refs(&d.handle(t(2, 2, 2, "John 3:16", true))).is_empty(),
        "older run"
    );
    clock.set(10_000);
    let out = d.handle(t(2, 3, 3, "John 3:16", true));
    assert_eq!(refs(&out), vec!["JHN 3:16"]);
    assert!(
        out.events
            .iter()
            .all(|e| e.session == SessionRev(2) && e.run == RunId(3))
    );
}

#[test]
fn det_03_reset_clears_context_and_keeps_settings() {
    let (mut d, clock) = detector("KJV", &["KJV"]);
    let mut s = d.settings().clone();
    s.floor = 0.5;
    d.handle(Input::SetSettings(s));
    d.handle(t(0, 0, 1, "John 3:16", true));
    assert!(d.context().established.is_some());
    assert!(d.reading_position().is_some());
    d.handle(Input::Reset {
        session: SessionRev(1),
    });
    assert!(
        d.context().established.is_none()
            && d.history().count() == 0
            && d.reading_position().is_none()
    );
    assert!((d.settings().floor - 0.5).abs() < f32::EPSILON);
    clock.set(1_000);
    assert!(
        refs(&d.handle(t(1, 0, 2, "verse 17", true))).is_empty(),
        "no context survives"
    );
    // Dedup windows reset too: the same verse right away is a new card.
    assert_eq!(
        refs(&d.handle(t(1, 0, 3, "John 3:16", true))),
        vec!["JHN 3:16"]
    );
}

#[test]
fn invariant_5_partials_never_commit_context() {
    let (mut d, _) = detector("KJV", &["KJV"]);
    d.handle(t(0, 0, 1, "Psalm 15 verse 4. Psalm 13", false));
    assert!(
        d.context().established.is_none()
            && d.context().parked.is_none()
            && d.history().count() == 0
    );
}

#[test]
fn det_50_validates_against_the_primary_translation() {
    // NIV installed but primary KJV missing: nothing verifies, nothing is emitted.
    let (mut d, _) = detector("KJV", &["NIV"]);
    let out = d.handle(t(0, 0, 1, "John 3:16", true));
    assert!(refs(&out).is_empty(), "DET-52: no text, no card");
}

#[test]
fn det_72_floor_and_auto_threshold_are_settings() {
    let (mut d, clock) = detector("KJV", &["KJV"]);
    let mut s = d.settings().clone();
    s.auto_threshold = 0.95;
    d.handle(Input::SetSettings(s));
    d.handle(t(0, 0, 1, "John 3:16", true));
    clock.set(50_000);
    // Contextual at 50 s: 0.84 → listed, not auto-eligible at 0.95.
    let out = d.handle(t(0, 0, 2, "verse 17", true));
    let card = out
        .events
        .iter()
        .find_map(|e| {
            if let DetectionEvent::Direct(c) = &e.event {
                Some(c.clone())
            } else {
                None
            }
        })
        .unwrap();
    assert!((card.confidence - 0.84).abs() < 1e-6 && !card.auto_eligible && !card.auto_target);
    let mut s = d.settings().clone();
    s.floor = 0.93;
    d.handle(Input::SetSettings(s));
    clock.set(80_000);
    assert!(
        refs(&d.handle(t(0, 0, 3, "verse 18", true))).is_empty(),
        "below floor"
    );
}

#[test]
fn det_71_confidence_bands() {
    let mut s = Session::kjv();
    let conf = |ev: &[rhema_detect::Emitted]| {
        ev.iter()
            .find_map(|e| {
                if let DetectionEvent::Direct(c) = &e.event {
                    Some(c.confidence)
                } else {
                    None
                }
            })
            .unwrap()
    };
    assert!((conf(&s.at(0).say("John 3:16")) - 0.99).abs() < 1e-6);
    assert!((conf(&s.at(10_000).say("verse 17")) - 0.92).abs() < 1e-6);
    assert!((conf(&s.at(50_000).say("verse 18")) - 0.84).abs() < 1e-6);
    assert!((conf(&s.at(60_000).say("Romans 8 1")) - 0.97).abs() < 1e-6);
    assert!(
        (conf(&s.at(70_000).say("3 5")) - 0.90).abs() < 1e-6,
        "bare pair correction"
    );
}

#[test]
fn det_66_paraphrases_never_auto_act() {
    let mut s = Session::kjv();
    s.set_auto(true);
    s.set_follow(true);
    let ev = s.at(0).say("Jesus wept");
    assert!(
        ev.iter()
            .any(|e| matches!(e.event, DetectionEvent::Paraphrase(_)))
    );
    assert!(ev.iter().all(|e| e.core_input(s.core.live.rev).is_none()));
    assert!(s.core.preview.is_none() && s.core.live_passage().is_none());
}

#[test]
fn det_78_operator_present_seeds_reading_and_wins() {
    let mut s = Session::kjv();
    s.set_auto(true);
    let p = rhema_detect::replay::parse_ref("JHN 3:16").unwrap();
    s.at(0).operator_present(p);
    assert_eq!(
        s.detector
            .reading_position()
            .map(|r| (r.book, r.chapter, r.verse)),
        Some((43, 3, 16))
    );
    let ev = s.at(2_000).say("next verse");
    assert_eq!(rhema_detect::replay::advances(&ev).len(), 1);
    assert_eq!(
        s.core.live_passage().map(|p| fmt_ref(&p)),
        Some("JHN 3:17".into())
    );
}
