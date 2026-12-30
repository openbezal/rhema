//! Journal: per-final commits, crash recovery, Continue, New session in one transaction.

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use rhema_store::documents::{KIND_SESSION, parse_document};
use rhema_store::journal::{
    EndReason, EventKind, JOURNAL_FILE, Journal, JournalError, NewSession, Segment,
};
use serde_json::json;

fn seg(ms: i64, text: &str) -> Segment {
    Segment {
        audio_start_ms: Some(ms),
        audio_end_ms: Some(ms + 1500),
        wall_at: "2026-12-27T09:02:12.000Z".into(),
        text: text.into(),
        confidence: Some(0.97),
    }
}

fn session(id: &str) -> NewSession {
    NewSession {
        id: id.into(),
        title: Some("Sunday service".into()),
        started_at: "2026-12-27T09:02:00.000Z".into(),
        app_version: "1.0.0".into(),
    }
}

fn queue_item(verse: u16) -> serde_json::Value {
    json!({ "ref": {"translation":"KJV","book":43,"chapter":3,"verse":verse}, "end": null, "book_label": "John",
            "text": "For God so loved the world", "source": "manual", "added_at": "2026-12-27T09:05:00.000Z" })
}

#[test]
fn finals_are_committed_immediately_and_survive_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let mut j = Journal::open(&path).unwrap();
    j.start_session(&session("s1")).unwrap();
    assert_eq!(
        j.append_segment(
            "s1",
            &seg(12_000, "And turn with me to John chapter three.")
        )
        .unwrap(),
        1
    );
    assert_eq!(
        j.append_segment("s1", &seg(19_000, "For God so loved the world"))
            .unwrap(),
        2
    );
    j.append_event(
        "s1",
        EventKind::QueueSnapshot,
        "2026-12-27T09:05:00.000Z",
        &json!([queue_item(16)]),
    )
    .unwrap();
    j.append_event(
        "s1",
        EventKind::QueueSnapshot,
        "2026-12-27T09:06:00.000Z",
        &json!([queue_item(16), queue_item(17)]),
    )
    .unwrap();
    j.append_event(
        "s1",
        EventKind::LivePresent,
        "2026-12-27T09:06:30.000Z",
        &json!({"at":"2026-12-27T09:06:30.000Z","action":"present","ref":{"translation":"KJV","book":43,"chapter":3,"verse":16},"end":null,"clear_mode":null}),
    )
    .unwrap();

    // While the writer is still running, another reader already sees every committed row.
    let peek = rusqlite::Connection::open(&path).unwrap();
    let n: i64 = peek
        .query_row("SELECT COUNT(*) FROM segments", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 2);
    drop(peek);

    // Crash: the process dies without a clean quit (simulated by forgetting the handle).
    std::mem::forget(j);

    let j = Journal::open(&path).unwrap();
    let rec = j.recovery().unwrap().expect("recovery offered");
    assert_eq!(rec.session.id, "s1");
    assert_eq!(
        (rec.transcript_lines, rec.queue_items),
        (2, 2),
        "latest queue snapshot wins"
    );
    // Continue: restores transcript and queue (Live is the caller's to keep cleared).
    let c = j.load("s1").unwrap();
    assert_eq!(c.transcript[1].text, "For God so loved the world");
    assert_eq!(c.queue.len(), 2);
    assert_eq!(c.live_log.len(), 1);
}

#[test]
fn clean_quit_ends_only_empty_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let mut j = Journal::open(&path).unwrap();
    j.start_session(&session("empty")).unwrap();
    assert!(j.clean_quit("empty").unwrap());
    j.start_session(&session("busy")).unwrap();
    j.append_segment("busy", &seg(0, "hello")).unwrap();
    assert!(
        !j.clean_quit("busy").unwrap(),
        "a non-empty session stays open"
    );
    j.close().unwrap();
    let j = Journal::open(&path).unwrap();
    assert_eq!(j.recovery().unwrap().unwrap().session.id, "busy");
    assert_eq!(
        j.past_sessions().unwrap()[0].end_reason.as_deref(),
        Some("clean_quit")
    );
}

#[test]
fn new_session_is_review_export_then_one_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut j = Journal::open(&dir.path().join(JOURNAL_FILE)).unwrap();
    j.start_session(&session("old")).unwrap();
    j.append_segment("old", &seg(12_000, "first line")).unwrap();
    j.append_event(
        "old",
        EventKind::QueueSnapshot,
        "2026-12-27T09:05:00.000Z",
        &json!([queue_item(16)]),
    )
    .unwrap();

    // Review: counts + a valid export document, captured before any dialog.
    let review = j.review("old", "1.0.0").unwrap();
    assert_eq!(
        (
            review.transcript_lines,
            review.queue_items,
            review.detections
        ),
        (1, 1, 0)
    );
    let bytes = review.document.to_json().unwrap();
    let back = parse_document(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert!(
        matches!(back, rhema_store::documents::Document::Session(ref d) if d.kind == KIND_SESSION && d.transcript.len() == 1)
    );

    // Clear: close old + open new atomically.
    j.commit_new_session("old", EndReason::NewSession, &session("new"))
        .unwrap();
    assert_eq!(j.open_session().unwrap().unwrap().id, "new");
    let past = j.past_sessions().unwrap();
    assert_eq!(past[0].id, "old");
    assert_eq!(past[0].end_reason.as_deref(), Some("new_session"));
    assert!(j.recovery().unwrap().is_none(), "the new session is empty");

    // Committing again from the stale id changes nothing.
    assert!(matches!(
        j.commit_new_session("old", EndReason::NewSession, &session("newer")),
        Err(JournalError::NotOpen(_))
    ));
    assert!(j.load("newer").is_err());

    // If the insert fails (duplicate id) the close is rolled back too.
    assert!(
        j.commit_new_session("new", EndReason::NewSession, &session("old"))
            .is_err()
    );
    assert_eq!(
        j.open_session().unwrap().unwrap().id,
        "new",
        "old session still open after a failed transaction"
    );

    // Appends to an ended session are refused.
    assert!(matches!(
        j.append_segment("old", &seg(0, "late")),
        Err(JournalError::NotOpen(_))
    ));
}

#[test]
fn compaction_and_pruning() {
    let dir = tempfile::tempdir().unwrap();
    let mut j = Journal::open(&dir.path().join(JOURNAL_FILE)).unwrap();
    j.start_session(&session("s")).unwrap();
    for i in 0..5 {
        j.append_event(
            "s",
            EventKind::QueueSnapshot,
            "2026-12-27T09:05:00.000Z",
            &json!([queue_item(16 + i)]),
        )
        .unwrap();
    }
    assert_eq!(j.compact("s").unwrap(), 4);
    assert_eq!(
        j.load("s").unwrap().queue[0].reference.passage.verse,
        20,
        "only the latest snapshot remains"
    );

    let mut prev = "s".to_owned();
    for i in 0..105 {
        let next = format!("t{i:03}");
        let mut ns = session(&next);
        ns.started_at = format!("2026-12-28T00:{:02}:{:02}.000Z", i / 60, i % 60);
        j.commit_new_session(&prev, EndReason::NewSession, &ns)
            .unwrap();
        prev = next;
    }
    assert_eq!(j.past_sessions().unwrap().len(), 105);
    assert_eq!(j.prune_ended(100).unwrap(), 5);
    let past = j.past_sessions().unwrap();
    assert_eq!(past.len(), 100);
    assert_eq!(past[0].id, "t103", "newest first");
}

#[test]
fn transcript_txt_format() {
    let dir = tempfile::tempdir().unwrap();
    let mut j = Journal::open(&dir.path().join(JOURNAL_FILE)).unwrap();
    j.start_session(&session("s")).unwrap();
    j.append_segment("s", &seg(12_000, "And turn with me to John chapter three."))
        .unwrap();
    j.append_segment("s", &seg(3_725_000, "For God so loved\nthe world"))
        .unwrap();
    let txt = j
        .load("s")
        .unwrap()
        .to_txt(UNIX_EPOCH + Duration::from_secs(1_798_369_200), 0);
    assert_eq!(
        txt,
        "Rhema transcript — Sunday service\nStarted 2026-12-27 09:02 (local) · Exported 2026-12-27 11:00\n\n[00:00:12] And turn with me to John chapter three.\n[01:02:05] For God so loved the world\n"
    );
    assert!(!txt.contains('\r') && !txt.starts_with('\u{feff}'));
}

#[test]
fn an_unreadable_journal_is_reported_not_recreated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    fs::write(&path, b"garbage that is not sqlite").unwrap();
    assert!(matches!(
        Journal::open(&path),
        Err(JournalError::Unreadable(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"garbage that is not sqlite");
}

#[test]
fn session_ids_are_uuid_v7() {
    let s = NewSession::now(None, "1.0.0");
    assert_eq!(s.id.len(), 36);
    assert_eq!(s.id.as_bytes()[14], b'7');
}

#[test]
fn a_malformed_payload_does_not_take_the_transcript_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let mut j = Journal::open(&path).unwrap();
    j.start_session(&session("s1")).unwrap();
    j.append_segment("s1", &seg(0, "the only copy of this sermon"))
        .unwrap();
    let at = "2026-12-27T09:05:00.000Z";
    j.append_event("s1", EventKind::QueueSnapshot, at, &json!([queue_item(16)]))
        .unwrap();
    // A writer bug, or a build with a different payload shape: one entry is not a queue item,
    // a later snapshot is not a list at all, and a Live entry has no action.
    j.append_event(
        "s1",
        EventKind::QueueSnapshot,
        at,
        &json!([queue_item(16), {"not": "a queue item"}, queue_item(17)]),
    )
    .unwrap();
    j.append_event("s1", EventKind::QueueSnapshot, at, &json!({"oops": true}))
        .unwrap();
    j.append_event("s1", EventKind::DetectionsSnapshot, at, &json!("nope"))
        .unwrap();
    j.append_event("s1", EventKind::LivePresent, at, &json!({"at": at}))
        .unwrap();
    j.append_event(
        "s1",
        EventKind::LiveClear,
        at,
        &json!({"at": at, "action": "clear", "clear_mode": "black"}),
    )
    .unwrap();
    std::mem::forget(j);

    let j = Journal::open(&path).unwrap();
    let rec = j
        .recovery()
        .expect("recovery must not fail on a bad payload")
        .expect("recovery offered");
    assert_eq!((rec.transcript_lines, rec.queue_items), (1, 2));
    let c = j.load("s1").unwrap();
    assert_eq!(c.transcript.len(), 1);
    assert_eq!(
        c.queue.len(),
        2,
        "the newest readable snapshot, minus the bad entry"
    );
    assert!(c.detections.is_empty());
    assert_eq!(c.live_log.len(), 1);
    assert_eq!(c.unreadable, 4, "what was skipped is counted, not hidden");
    // New session's review and export still work.
    let review = j.review("s1", "1.0.0").unwrap();
    assert_eq!(review.transcript_lines, 1);
    review.document.to_json().unwrap();
}

#[test]
fn a_session_left_open_is_never_hidden_behind_a_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(JOURNAL_FILE);
    let mut j = Journal::open(&path).unwrap();

    // An empty session left open by a crash, stamped by a clock that was ahead.
    let mut ahead = session("ahead-empty");
    ahead.started_at = "2030-01-01T00:00:00.000Z".into();
    j.start_session(&ahead).unwrap();
    // The service itself, started after the clock was corrected.
    j.start_session(&session("service")).unwrap();
    j.append_segment("service", &seg(0, "hello")).unwrap();
    std::mem::forget(j);

    let mut j = Journal::open(&path).unwrap();
    let rec = j.recovery().unwrap().expect("the service is recoverable");
    assert_eq!(rec.session.id, "service");
    assert_eq!(j.open_session().unwrap().unwrap().id, "service");

    // Starting another session without going through New session must not orphan it either:
    // it moves to Past sessions instead of staying open and invisible.
    let mut next = session("next");
    next.started_at = "2026-12-27T12:00:00.000Z".into();
    j.start_session(&next).unwrap();
    assert_eq!(j.open_session().unwrap().unwrap().id, "next");
    let past: Vec<String> = j
        .past_sessions()
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert!(past.contains(&"service".to_owned()), "{past:?}");
    assert_eq!(j.load("service").unwrap().transcript.len(), 1);
    let open: i64 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE ended_at IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(open, 1);
}
