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
    fn get<'a>(&'a self, ask: Ask<'a>) -> BoxFuture<'a, Result<Reply, FetchError>> {
        Box::pin(async move {
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            let _guard = Running(Arc::clone(&self.running));
            self.most.fetch_max(now, Ordering::SeqCst);
            let asked = match ask {
                Ask::Words(q) => q.to_owned(),
                Ask::Page(site, path) => format!("{}: {path}", site.name()),
            };
            self.asked.lock().unwrap().push(asked);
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
        ..Reply::default()
    }))
}

fn ok(body: serde_json::Value) -> Option<Result<Reply, FetchError>> {
    Some(Ok(Reply {
        status: 200,
        body: body.to_string().into_bytes(),
        ..Reply::default()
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
            body: b"<html>".to_vec(),
            ..Reply::default()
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

const CEE_WORDS: &str = include_str!("fixtures/ceenaija-words.html");
const CEE_NONE: &str = include_str!("fixtures/ceenaija-no-words.html");
const AGL_WORDS: &str = include_str!("fixtures/africangospellyrics-words.html");

fn html(body: &str) -> Option<Result<Reply, FetchError>> {
    Some(Ok(Reply {
        status: 200,
        body: body.as_bytes().to_vec(),
        ..Reply::default()
    }))
}

fn moved(to: &str) -> Option<Result<Reply, FetchError>> {
    Some(Ok(Reply {
        status: 301,
        location: Some(to.into()),
        ..Reply::default()
    }))
}

fn cee(path: &str) -> Page {
    Page {
        site: Site::CeeNaija,
        path: path.into(),
    }
}

fn agl(path: &str) -> Page {
    Page {
        site: Site::AfricanGospelLyrics,
        path: path.into(),
    }
}

fn wanted(pages: Vec<Page>) -> Wanted {
    Wanted {
        title: "Dawn Song".into(),
        singer: "The Test Choir".into(),
        pages,
    }
}

fn row(id: u64, title: &str, artist: &str) -> serde_json::Value {
    json!({"id": id, "trackName": title, "artistName": artist, "plainLyrics": format!("{WORDS} {id}")})
}

fn ids(found: &[Found]) -> Vec<(Site, u64)> {
    found.iter().map(|f| (f.site, f.id)).collect()
}

#[tokio::test]
async fn the_songs_own_words_come_first() {
    let (s, f) = setup(vec![ok(json!([
        row(1, "Dawn Song (Live)", "The Test Choir"),
        row(2, "Dawn Song", "The Others"),
        row(3, "Dáwn  song!", "Test Choir feat. Ada"),
        row(4, "Dawn Song", "Choir of Tests"),
    ]))]);
    let found = f.song(&wanted(vec![cee("a/")])).await.unwrap();
    let lrc = |id| (Site::LrcLib, id);
    assert_eq!(ids(&found), [lrc(3), lrc(4), lrc(1), lrc(2)]);
    assert_eq!(s.asked.lock().unwrap()[..], ["Dawn Song The Test Choir"]);
}

#[tokio::test]
async fn pages_are_opened_only_without_a_match() {
    let (s, f) = setup(vec![
        ok(json!([row(2, "Dawn Song", "The Others")])),
        html(CEE_NONE),
        status(404, None),
        html(AGL_WORDS),
    ]);
    let pages = vec![cee("a/"), cee("b/"), agl("2020/01/02/c/"), cee("never/")];
    let found = f.song(&wanted(pages)).await.unwrap();
    assert_eq!(
        s.asked.lock().unwrap()[..],
        [
            "Dawn Song The Test Choir",
            "CeeNaija: a/",
            "CeeNaija: b/",
            "AfricanGospelLyrics: 2020/01/02/c/"
        ]
    );
    assert_eq!(s.most.load(Ordering::SeqCst), 1, "one request at a time");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].site, Site::AfricanGospelLyrics);
    assert_eq!(found[0].title, "Dawn Song", "not the page's own title");
    assert_eq!(found[0].artist, "The Test Choir");
    assert_eq!(found[1].id, 2);
}

#[tokio::test]
async fn a_failure_shows_only_when_nothing_was_found() {
    let refused = Err(FindError::Refused { status: 403 });
    let (_, f) = setup(vec![
        ok(json!([row(2, "Dawn Song", "The Others")])),
        status(403, None),
        ok(json!([])),
        status(403, None),
        html(CEE_NONE),
        Some(Err(FetchError::NoConnection)),
        html(CEE_WORDS),
        ok(json!([])),
        html(CEE_NONE),
        ok(json!([])),
        html("<html><title>Just a moment...</title></html>"),
        ok(json!([])),
        html("<html><p>Under repair</p></html>"),
    ]);
    let one = wanted(vec![cee("a/")]);
    assert_eq!(f.song(&one).await.unwrap().len(), 1);
    assert_eq!(f.song(&wanted(vec![cee("a/"), cee("b/")])).await, refused);
    let found = f.song(&one).await.unwrap();
    assert_eq!(found[0].site, Site::CeeNaija, "LRCLIB was not needed");
    assert_eq!(f.song(&one).await, Ok(vec![]));
    assert_eq!(
        f.song(&one).await,
        Err(FindError::Refused { status: 200 }),
        "a robot check is a refusal"
    );
    assert_eq!(f.song(&one).await, Err(FindError::BadAnswer));
    let nameless = Wanted {
        title: " ?".into(),
        ..one
    };
    assert_eq!(f.song(&nameless).await, Err(FindError::EmptySearch));
}

#[tokio::test(start_paused = true)]
async fn each_request_has_its_own_time_limit() {
    let (_, f) = setup(vec![None, None, html(AGL_WORDS)]);
    let start = Instant::now();
    let found = f.song(&wanted(vec![cee("a/"), agl("b/")])).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(start.elapsed(), TIMEOUT * 2);
}

#[tokio::test(start_paused = true)]
async fn a_picked_song_cancels_and_is_cancelled() {
    let (s, f) = setup(vec![None, ok(json!([])), None, ok(json!([]))]);
    let start = |f: &Arc<Finder>, song: bool| {
        let f = Arc::clone(f);
        tokio::spawn(async move {
            if song {
                f.song(&wanted(vec![cee("a/")])).await
            } else {
                f.search("dusk").await
            }
        })
    };
    let search = start(&f, false);
    tokio::task::yield_now().await;
    let song = start(&f, true);
    assert_eq!(search.await.unwrap(), Err(FindError::Cancelled));
    while s.asked.lock().unwrap().len() < 3 {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.search("dusk").await, Ok(vec![]));
    assert_eq!(song.await.unwrap(), Err(FindError::Cancelled));
    assert_eq!(s.most.load(Ordering::SeqCst), 1);
    assert_eq!(s.running.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_wait_is_kept_for_each_site() {
    let (s, f) = setup(vec![
        ok(json!([])),
        status(503, Some("60")),
        html(AGL_WORDS),
        status(429, Some("20")),
        html(AGL_WORDS),
        ok(json!([])),
        html(CEE_WORDS),
    ]);
    let both = wanted(vec![cee("a/"), agl("b/")]);
    let site = |r: Result<Vec<Found>, _>| r.unwrap()[0].site;
    assert_eq!(site(f.song(&both).await), Site::AfricanGospelLyrics);
    assert_eq!(site(f.song(&both).await), Site::AfricanGospelLyrics);
    assert_eq!(s.asked.lock().unwrap().len(), 5, "CeeNaija was left alone");
    let wait = |secs| {
        Err(FindError::Wait {
            retry_in: Duration::from_secs(secs),
        })
    };
    assert_eq!(f.search("a").await, wait(20));
    tokio::time::advance(Duration::from_secs(60)).await;
    assert_eq!(site(f.song(&both).await), Site::CeeNaija);
}

#[tokio::test]
async fn one_redirect_on_the_same_site() {
    let empty = || ok(json!([]));
    let (s, f) = setup(vec![
        empty(),
        moved("https://www.ceenaija.com/new-place/"),
        html(CEE_WORDS),
        empty(),
        moved("/new-place/"),
        moved("/third/"),
    ]);
    let one = wanted(vec![cee("a/")]);
    assert_eq!(f.song(&one).await.unwrap()[0].site, Site::CeeNaija);
    assert_eq!(s.asked.lock().unwrap()[2], "CeeNaija: new-place/");
    let refused = Err(FindError::Refused { status: 301 });
    assert_eq!(f.song(&one).await, refused, "a second one is not followed");

    for to in [
        "http://www.ceenaija.com/a/",
        "https://ceenaija.com/a/",
        "https://www.ceenaija.com.example.org/a/",
        "https://www.ceenaija.com:8443/a/",
        "https://www.ceenaija.com@example.org/a/",
        "https://africangospellyrics.com/a/",
        "a/",
    ] {
        let (s, f) = setup(vec![empty(), moved(to)]);
        assert_eq!(f.song(&one).await, refused, "{to}");
        assert_eq!(s.asked.lock().unwrap().len(), 2);
    }
    for to in ["//example.org/a/", "/wp-login.php", "/a/?s=b"] {
        let (s, f) = setup(vec![empty(), moved(to)]);
        assert_eq!(f.song(&one).await, Err(FindError::BadAnswer), "{to}");
        assert_eq!(s.asked.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn bad_paths_are_never_asked() {
    let long = "a".repeat(MAX_PATH + 1);
    for path in [
        "",
        "/a/",
        "//example.org/",
        "a//b",
        "../a",
        "a/../wp-admin/",
        "./wp-admin/",
        "a/./b",
        "https://example.org/",
        "javascript:a",
        "a?s=b",
        "?page_id=1",
        "a#b",
        "a b",
        "a\r\nHost: b",
        "a\u{0}",
        "a\\b",
        "a@b",
        "%2e%2e/a",
        "a%2Fb",
        "a%3Fs=b",
        "a%",
        "a%zz",
        "wp-admin/",
        "WP-Admin/admin-ajax.php",
        "wp-login.php",
        "wp-json/wp/v2/posts",
        "search/dawn/",
        &long,
    ] {
        for page in [cee(path), agl(path)] {
            let (s, f) = setup(vec![ok(json!([]))]);
            let r = f.song(&wanted(vec![page])).await;
            assert_eq!(r, Err(FindError::BadAnswer), "{path:?}");
            assert_eq!(s.asked.lock().unwrap().len(), 1, "{path:?}");
        }
    }
    assert_eq!(Ask::Page(Site::AfricanGospelLyrics, "next/").target(), None);
    assert_eq!(Ask::Page(Site::LrcLib, "a/").target(), None);
    let to = |p| Ask::Page(Site::CeeNaija, p).target();
    assert_eq!(
        to("test-choir-dawn-song/").as_deref(),
        Some("/test-choir-dawn-song/")
    );
    assert_eq!(to("%e1%bb%8d-dawn/").as_deref(), Some("/%e1%bb%8d-dawn/"));
    assert_eq!(to("ọ-dawn/").as_deref(), Some("/%E1%BB%8D-dawn/"));
}

/// Needs the network, so it never runs by itself. Opens one page of each site by way of `song`
/// and prints counts only.
#[tokio::test]
#[ignore = "asks lrclib.net, www.ceenaija.com and africangospellyrics.com"]
async fn real_pages() {
    let f = Finder::new(Arc::new(LrcLib::new("test")));
    for page in [
        cee("karen-clark-sheard-a-secret-place/"),
        agl("2018/01/20/i-love-you-lyrics-by-sinach/"),
    ] {
        let site = page.site;
        // No such title on LRCLIB, so that the page is opened.
        let found = f
            .song(&Wanted {
                title: "Zzqx Rhema Test".into(),
                singer: "Zzqx".into(),
                pages: vec![page],
            })
            .await
            .unwrap();
        let first = &found[0];
        println!(
            "{}: {} lines, {} parts",
            site.name(),
            first.words.lines().filter(|l| !l.is_empty()).count(),
            first.parts
        );
        assert_eq!(first.site, site);
    }
}
