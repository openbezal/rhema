//! The session journal: crash recovery, New session, and saving a session to a file.

use std::fs;

use rhema_core::{Action, Input, LiveContent, QueueOrigin, RunId, Segment};
use rhema_store::documents::LiveAction;
use rhema_store::journal::{JOURNAL_FILE, Journal};
use rhema_ui::AppState;
use rhema_ui::data::{DataRequest, Dialog, SessionCounts};
use rune::{Key, Runtime};

use super::home::{Home, act, crash, dialog, pass, quit, until};
use super::{click, feed, hear_direct, hear_paraphrases, press, v};

fn say(rt: &mut Runtime<AppState>, n: u64, text: &str) {
    let session = rt.state.core.session;
    let run = RunId(1);
    if rt.state.core.run.is_none() {
        feed(rt, Input::RunStarted(run));
    }
    let segment = Segment { utterance: n, text: text.into(), start_ms: n * 1000, end_ms: n * 1000 + 900, replayed: false };
    feed(rt, Input::Transcript { segment, is_final: true, session, run });
}

/// A service in progress: two lines, a direct reference, a paraphrase, a queue of two, John 3:16 on air.
fn service(home: &Home) -> Runtime<AppState> {
    let mut rt = home.launch();
    say(&mut rt, 1, "turn with me to John chapter three");
    say(&mut rt, 2, "for God so loved the world");
    hear_direct(&mut rt, v(43, 3, 16));
    hear_paraphrases(&mut rt, &[v(45, 8, 28)]);
    act(&mut rt, Action::QueueAddPassage(v(43, 3, 17), QueueOrigin::Manual));
    act(&mut rt, Action::QueueAddPassage(v(19, 23, 1), QueueOrigin::Direct));
    act(&mut rt, Action::PresentPassage(v(43, 3, 16)));
    feed(&mut rt, Input::OutputsAvailable(true));
    act(&mut rt, Action::LiveSet(true));
    assert!(rt.state.core.on_air);
    rt
}

fn recovered(rt: &Runtime<AppState>) -> SessionCounts {
    match rt.state.ui.data.dialog() {
        Some(Dialog::Recovery(c)) => c.clone(),
        other => panic!("{other:?}"),
    }
}

fn lines(s: &AppState) -> Vec<String> {
    s.core.feeds.transcript.finals.iter().map(|f| f.text.to_string()).collect()
}

#[test]
fn a_crash_brings_back_transcript_and_queue_off_air() {
    let home = Home::new();
    crash(service(&home));

    let mut rt = home.launch();
    until(&mut rt, "the question", |s| dialog(s) == Some("recovery"));
    let c = recovered(&rt);
    assert_eq!((c.transcript, c.queue, c.direct, c.paraphrases, c.unreadable), (2, 2, 1, 1, 0));
    // Nothing on the desk answers for the operator.
    press(&mut rt, Key::Text("l".into()), false);
    press(&mut rt, Key::Escape, false);
    press(&mut rt, Key::Enter, false);
    assert_eq!(dialog(&rt.state), Some("recovery"));
    assert!(!rt.state.core.on_air);

    // Even with Auto on, what comes back stays off the screen.
    act(&mut rt, Action::AutoSet(true));
    click(&mut rt, "recovery-continue");
    until(&mut rt, "the session", |s| !s.core.queue.is_empty());
    let s = &rt.state;
    assert_eq!(lines(s), ["turn with me to John chapter three", "for God so loved the world"]);
    let queue: Vec<_> = s.core.queue.iter().map(|q| (q.passage, q.origin)).collect();
    assert_eq!(queue, [(v(43, 3, 17), QueueOrigin::Manual), (v(19, 23, 1), QueueOrigin::Direct)]);
    assert_eq!((s.core.feeds.direct.len(), s.core.feeds.paraphrases.len()), (1, 1));
    assert!(!s.core.on_air && matches!(s.core.live.content, LiveContent::Cleared(_)));
    assert!(s.core.queue.iter().all(|q| q.added_at <= s.now), "times stay in the past");
    pass(&mut rt, 1200);
    assert!(!rt.state.core.on_air && rt.state.core.live_passage().is_none());

    // The same session goes on, and a quit offers all of it again.
    say(&mut rt, 1, "and we know that all things work together");
    quit(rt);
    let mut rt = home.launch();
    until(&mut rt, "the question", |s| dialog(s) == Some("recovery"));
    assert_eq!((recovered(&rt).transcript, recovered(&rt).queue), (3, 2));
    quit(rt);
}

#[test]
fn the_question_counts_entries_it_cannot_read() {
    let home = Home::new();
    crash(service(&home));
    let mut j = Journal::open(&home.data().join(JOURNAL_FILE)).unwrap();
    let id = j.open_session().unwrap().unwrap().id;
    let odd = serde_json::json!({"not": "a live entry"});
    j.append_event(&id, rhema_store::journal::EventKind::LivePresent, &rhema_store::clock::now(), &odd).unwrap();
    j.close().unwrap();
    let mut rt = home.launch();
    until(&mut rt, "the question", |s| dialog(s) == Some("recovery"));
    assert_eq!(recovered(&rt).unreadable, 1);
    quit(rt);
}

#[test]
fn an_empty_session_is_not_offered() {
    let home = Home::new();
    crash(home.launch());
    let mut rt = home.launch();
    pass(&mut rt, 100);
    assert_eq!(dialog(&rt.state), None);
    quit(rt);
}

#[test]
fn starting_new_after_a_crash_closes_the_old_session() {
    let home = Home::new();
    crash(service(&home));
    let mut rt = home.launch();
    until(&mut rt, "the question", |s| dialog(s) == Some("recovery"));
    click(&mut rt, "recovery-new");
    until(&mut rt, "the review", |s| dialog(s) == Some("new session"));
    click(&mut rt, "new-session-cancel");
    assert_eq!(dialog(&rt.state), Some("recovery"), "Back returns to the question");
    click(&mut rt, "recovery-new");
    until(&mut rt, "the review", |s| dialog(s) == Some("new session"));
    click(&mut rt, "new-session-ok");
    until(&mut rt, "the new session", |s| dialog(s).is_none());
    assert!(rt.state.core.queue.is_empty());
    quit(rt);
    let j = Journal::open(&home.data().join(JOURNAL_FILE)).unwrap();
    assert!(j.recovery().unwrap().is_none());
    let past = j.past_sessions().unwrap();
    assert!(past.iter().any(|s| s.end_reason.as_deref() == Some("recovered_new")));
}

#[test]
fn new_session_is_reviewed_saved_and_only_then_cleared() {
    let home = Home::new();
    let mut rt = service(&home);
    click(&mut rt, "new-session");
    until(&mut rt, "the review", |s| dialog(s) == Some("new session"));

    // On air and listening: the button does nothing.
    click(&mut rt, "new-session-ok");
    assert_eq!(rhema_ui::data::new_session_blocker(&rt.state), Some("Stop transcription first"));
    feed(&mut rt, Input::RunEnded(RunId(1)));
    assert_eq!(rhema_ui::data::new_session_blocker(&rt.state), Some("Go off air first"));
    click(&mut rt, "new-session-ok");
    assert_eq!(rt.state.core.queue.len(), 2);
    act(&mut rt, Action::LiveSet(false));
    assert_eq!(rhema_ui::data::new_session_blocker(&rt.state), None);

    // A cancelled save and a failed one leave everything as it is.
    click(&mut rt, "save-session-text");
    rt.resolve_file_dialog(None).unwrap();
    click(&mut rt, "save-session-full");
    rt.resolve_file_dialog(Some(home.path("no-such-folder").join("x.json"))).unwrap();
    until(&mut rt, "the failure", |s| super::home::toast(s).contains("not saved"));
    assert_eq!((dialog(&rt.state), rt.state.core.queue.len()), (Some("new session"), 2));

    for (key, file) in [("save-session-text", "s.txt"), ("save-session-full", "s.json")] {
        click(&mut rt, key);
        rt.resolve_file_dialog(Some(home.path(file))).unwrap();
        let path = home.path(file);
        until(&mut rt, "the file", |_| path.exists());
    }
    let text = fs::read_to_string(home.path("s.txt")).unwrap();
    assert!(text.contains("[00:00:02] for God so loved the world"), "{text}");
    let doc = rhema_store::documents::open_session_reference(&home.path("s.json")).unwrap();
    assert_eq!((doc.transcript.len(), doc.queue.len()), (2, 2));
    let live: Vec<_> = doc.live_log.iter().map(|l| (l.action, l.reference.as_ref().map(|r| r.passage))).collect();
    assert_eq!(live, [(LiveAction::Present, Some(v(43, 3, 16).first()))], "what the congregation saw");

    click(&mut rt, "new-session-ok");
    until(&mut rt, "the new session", |s| s.core.session.0 == 1);
    let s = &rt.state;
    assert!(s.core.queue.is_empty() && lines(s).is_empty() && s.core.live_passage().is_none());
    assert_eq!(dialog(s), None);

    // The next service is recovered on its own.
    say(&mut rt, 1, "good evening");
    crash(rt);
    let mut rt = home.launch();
    until(&mut rt, "the question", |s| dialog(s) == Some("recovery"));
    assert_eq!((recovered(&rt).transcript, recovered(&rt).queue), (1, 0));
    quit(rt);
}

#[test]
fn a_session_that_changed_since_the_review_is_shown_again() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::QueueAddPassage(v(43, 3, 17), QueueOrigin::Manual));
    click(&mut rt, "new-session");
    until(&mut rt, "the review", |s| dialog(s) == Some("new session"));
    act(&mut rt, Action::QueueAddPassage(v(43, 3, 18), QueueOrigin::Manual));
    click(&mut rt, "new-session-ok");
    until(&mut rt, "the second review", |s| {
        matches!(s.ui.data.dialog(), Some(Dialog::NewSession(n)) if n.changed && n.counts.queue == 2)
    });
    assert_eq!(rt.state.core.queue.len(), 2);
    click(&mut rt, "new-session-ok");
    until(&mut rt, "the new session", |s| s.core.queue.is_empty());
    quit(rt);
}

#[test]
fn a_journal_that_cannot_be_opened_is_announced_and_can_still_be_saved() {
    let home = Home::new();
    fs::create_dir_all(home.data()).unwrap();
    let file = home.data().join(JOURNAL_FILE);
    fs::write(&file, b"not a journal").unwrap();
    let mut rt = home.launch();
    until(&mut rt, "the banner", |s| s.ui.data.not_saving.is_some());
    say(&mut rt, 1, "still worth keeping");
    click(&mut rt, "export-now");
    until(&mut rt, "the file window", |_| true);
    pass(&mut rt, 100);
    rt.resolve_file_dialog(Some(home.path("now.json"))).unwrap();
    let path = home.path("now.json");
    until(&mut rt, "the file", |_| path.exists());
    let doc = rhema_store::documents::open_session_reference(&path).unwrap();
    assert_eq!(doc.transcript[0].text, "still worth keeping");
    assert_eq!(fs::read(&file).unwrap(), b"not a journal");

    // Once the way is clear it recovers by itself and writes what waited.
    fs::remove_file(&file).unwrap();
    pass(&mut rt, 5_500);
    assert_eq!(rt.state.ui.data.not_saving, None);
    quit(rt);
    let j = Journal::open(&file).unwrap();
    assert_eq!(j.recovery().unwrap().unwrap().transcript_lines, 1);
}

#[test]
fn a_reset_from_elsewhere_still_closes_the_session() {
    let home = Home::new();
    let mut rt = home.launch();
    act(&mut rt, Action::QueueAddPassage(v(43, 3, 17), QueueOrigin::Manual));
    act(&mut rt, Action::SessionNew);
    assert_eq!(rt.state.core.session.0, 1);
    rt.update(|s, _| rhema_ui::data::ask(s, DataRequest::ReviewSession));
    until(&mut rt, "the review", |s| dialog(s) == Some("new session"));
    match rt.state.ui.data.dialog() {
        Some(Dialog::NewSession(n)) => assert_eq!(n.counts.queue, 0),
        other => panic!("{other:?}"),
    }
    quit(rt);
}
