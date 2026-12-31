use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use super::*;
use crate::parse::GroupKind;

/// Answers from a list; `None` never answers.
struct Script {
    replies: std::sync::Mutex<Vec<Option<Result<Reply, FetchError>>>>,
    asked: std::sync::Mutex<Vec<String>>,
    running: Arc<AtomicUsize>,
    most: AtomicUsize,
}

struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Fetch for Script {
    fn get<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Reply, FetchError>> {
        Box::pin(async move {
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            let _guard = Running(Arc::clone(&self.running));
            self.most.fetch_max(now, Ordering::SeqCst);
            self.asked.lock().unwrap().push(query.to_owned());
            let next = self.replies.lock().unwrap().remove(0);
            match next {
                Some(r) => r,
                None => std::future::pending().await,
            }
        })
    }
}

fn setup(replies: Vec<Option<Result<Reply, FetchError>>>) -> (Arc<Script>, Arc<Finder>) {
    let s = Arc::new(Script {
        replies: std::sync::Mutex::new(replies),
        asked: Default::default(),
        running: Default::default(),
        most: Default::default(),
    });
    let f = Arc::new(Finder::new(Arc::clone(&s) as Arc<dyn Fetch>));
    (s, f)
}

fn status(status: u16, retry_after: Option<&str>) -> Option<Result<Reply, FetchError>> {
    Some(Ok(Reply {
        status,
        retry_after: retry_after.map(Into::into),
        body: Vec::new(),
    }))
}

fn ok(body: serde_json::Value) -> Option<Result<Reply, FetchError>> {
    Some(Ok(Reply {
        status: 200,
        retry_after: None,
        body: body.to_string().into_bytes(),
    }))
}

const WORDS: &str = "Dawn is near\nWake up\n\nSing it out\n\nNoon is here\n\nSing it out";

#[tokio::test]
async fn results_have_words_and_parts() {
    let (s, f) = setup(vec![ok(json!([
        {"id": 1, "trackName": "Dawn Song", "artistName": "The Test Choir", "albumName": "", "duration": 9.5,
         "plainLyrics": WORDS, "syncedLyrics": null, "extra": {"a": 1}},
        {"id": 2, "trackName": "Dawn  song", "artistName": "the test choir", "plainLyrics": WORDS},
        {"id": 3, "trackName": "Quiet", "instrumental": true, "plainLyrics": null},
        {"id": 4, "name": "Timed", "syncedLyrics": "[00:01.00]Only timed words"},
        {}
    ]))]);
    let found = f.search("  dawn   song ").await.unwrap();
    assert_eq!(s.asked.lock().unwrap()[..], ["dawn song"]);
    let ids: Vec<_> = found.iter().map(|f| (f.id, f.parts)).collect();
    assert_eq!(ids, [(1, 3), (4, 1)]);
    assert_eq!(found[1].words, "Only timed words");

    let mut draft = found[0].draft(2);
    assert!(draft.guessed_names);
    assert_eq!(draft.groups[1].kind, GroupKind::Chorus);
    draft.rename_group(1, "Refrain").unwrap();
    let song = found[0].into_song(&draft);
    song.check().unwrap();
    assert_eq!(song.groups()[1].name, "Refrain");
    assert_eq!(song.credits.singer.as_deref(), Some("The Test Choir"));
    assert!(
        song.credits.authors.is_empty(),
        "the singer may not have written it"
    );
    assert!(song.credits.is_missing());
}

#[tokio::test(start_paused = true)]
async fn slow_offline_and_refused() {
    let (_, f) = setup(vec![
        None,
        Some(Err(FetchError::NoConnection)),
        status(500, None),
        status(301, None),
        Some(Ok(Reply {
            status: 200,
            retry_after: None,
            body: b"<html>".to_vec(),
        })),
        Some(Err(FetchError::TooLarge)),
        ok(json!([])),
    ]);
    let start = Instant::now();
    assert_eq!(f.search("a").await, Err(FindError::TooSlow));
    assert_eq!(start.elapsed(), TIMEOUT);
    assert_eq!(f.search("a").await, Err(FindError::Offline));
    assert_eq!(f.search("a").await, Err(FindError::Refused { status: 500 }));
    assert_eq!(f.search("a").await, Err(FindError::Refused { status: 301 }));
    assert_eq!(f.search("a").await, Err(FindError::BadAnswer));
    assert_eq!(f.search("a").await, Err(FindError::BadAnswer));
    assert_eq!(f.search("a").await, Ok(vec![]));
    assert_eq!(f.search(" ?! ").await, Err(FindError::EmptySearch));
}

#[tokio::test(start_paused = true)]
async fn retry_after_is_obeyed() {
    let (s, f) = setup(vec![
        status(429, Some("120")),
        ok(json!([])),
        status(429, None),
    ]);
    let wait = |secs| {
        Err(FindError::Wait {
            retry_in: Duration::from_secs(secs),
        })
    };
    assert_eq!(f.search("a").await, wait(120));
    tokio::time::advance(Duration::from_secs(119)).await;
    assert_eq!(f.search("a").await, wait(1));
    assert_eq!(
        s.asked.lock().unwrap().len(),
        1,
        "nothing was sent meanwhile"
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(f.search("a").await, Ok(vec![]));
    assert_eq!(f.search("a").await, wait(30));
}

#[tokio::test(start_paused = true)]
async fn a_newer_search_cancels_the_older() {
    let (s, f) = setup(vec![None, ok(json!([])), None]);
    let old = tokio::spawn({
        let f = Arc::clone(&f);
        async move { f.search("daw").await }
    });
    tokio::task::yield_now().await;
    assert_eq!(s.running.load(Ordering::SeqCst), 1);
    assert_eq!(f.search("dawn").await, Ok(vec![]));
    assert_eq!(old.await.unwrap(), Err(FindError::Cancelled));
    assert_eq!(s.most.load(Ordering::SeqCst), 1, "one request at a time");

    let closed = tokio::spawn({
        let f = Arc::clone(&f);
        async move { f.search("dusk").await }
    });
    tokio::task::yield_now().await;
    f.cancel();
    assert_eq!(closed.await.unwrap(), Err(FindError::Cancelled));
    assert_eq!(
        s.running.load(Ordering::SeqCst),
        0,
        "the request was dropped"
    );
}

#[test]
fn retry_after_forms() {
    assert_eq!(wait_time(" 5 "), Some(Duration::from_secs(5)));
    assert_eq!(
        http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
        Some(784_111_777)
    );
    assert_eq!(
        wait_time("Sun, 06 Nov 1994 08:49:37 GMT"),
        Some(Duration::ZERO)
    );
    assert_eq!(wait_time("soon"), None);
    assert_eq!(wait_time("-1"), None);
}
