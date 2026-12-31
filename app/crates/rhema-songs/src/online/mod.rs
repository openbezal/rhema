//! Find online (SONG-121 – SONG-126): words from LRCLIB, asked directly, and for one song picked
//! from a singer's list also from its page on CeeNaija or AfricanGospelLyrics.
//!
//! [`Finder`] holds the rules (one request at a time, 8 s, `Retry-After`, a newer search cancels
//! an older one) and [`Fetch`] is the network, so tests never need one. Everything is async and
//! must run on a tokio runtime with time enabled. Nothing is logged: a search is the operator's
//! business.

mod html;
mod http;
mod page;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

pub use http::LrcLib;

use crate::fold::fold;
use crate::model::{Song, limits};
use crate::parse::{ParseOptions, Parsed, name_parts, normalise, plain_from_synced};

/// Wait this long after the last keystroke before searching (SONG-123).
pub const TYPING_PAUSE: Duration = Duration::from_millis(600);
/// SONG-126.
pub const TIMEOUT: Duration = Duration::from_secs(8);
/// Largest answer read. A full page of 20 results is about 150 KB.
pub const MAX_ANSWER: usize = 2 * 1024 * 1024;
/// How long to wait after a refusal that does not say.
const DEFAULT_WAIT: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_QUERY_CHARS: usize = 200;
/// Pages opened for one picked song at most. A song has one or two.
const MAX_PAGES: usize = 4;
const MAX_PATH: usize = 500;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Where words came from. Shown to the operator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Site {
    #[default]
    LrcLib,
    CeeNaija,
    AfricanGospelLyrics,
}

impl Site {
    pub fn name(self) -> &'static str {
        match self {
            Self::LrcLib => "LRCLIB",
            Self::CeeNaija => "CeeNaija",
            Self::AfricanGospelLyrics => "AfricanGospelLyrics",
        }
    }

    /// The only hosts ever asked, always over https.
    fn host(self) -> &'static str {
        match self {
            Self::LrcLib => "lrclib.net",
            Self::CeeNaija => "www.ceenaija.com",
            Self::AfricanGospelLyrics => "africangospellyrics.com",
        }
    }

    /// First folders the site's robots.txt asks programs to leave alone (read on 2026-12-31).
    /// Everything starting with `wp-` is refused as well.
    fn closed(self) -> &'static [&'static str] {
        match self {
            Self::LrcLib => &[],
            Self::CeeNaija => &["readme.html", "search", "xmlrpc.php"],
            Self::AfricanGospelLyrics => &[
                "activate",
                "cgi-bin",
                "mshots",
                "next",
                "press-this.php",
                "public.api",
                "remote-login.php",
                "search",
                "xmlrpc.php",
            ],
        }
    }
}

/// One song picked from a singer's list.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub title: String,
    pub singer: String,
    /// Tried in order when LRCLIB has no words for this title.
    pub pages: Vec<Page>,
}

/// One song's page.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub site: Site,
    /// Without a leading slash, such as `singer-song-title/`.
    pub path: String,
}

/// One request, always a GET.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask<'a> {
    /// LRCLIB's search.
    Words(&'a str),
    /// One page of a site.
    Page(Site, &'a str),
}

impl Ask<'_> {
    fn site(self) -> Site {
        match self {
            Self::Words(_) => Site::LrcLib,
            Self::Page(site, _) => site,
        }
    }

    /// The path and query to ask for, or `None` when it must not be asked.
    fn target(self) -> Option<String> {
        match self {
            Self::Words(query) => Some(format!("/api/search?q={}", encode(query))),
            Self::Page(site, path) => page_target(site, path),
        }
    }
}

/// Checks a page's path. Only plain folders and names pass: no query, no way out of the site and
/// nothing its robots.txt closes.
fn page_target(site: Site, path: &str) -> Option<String> {
    if site == Site::LrcLib || path.is_empty() || path.len() > MAX_PATH || path.starts_with('/') {
        return None;
    }
    let mut out = String::from("/");
    let mut rest = path;
    while let Some(c) = rest.chars().next() {
        let (one, tail) = rest.split_at(c.len_utf8());
        rest = tail;
        match c {
            '/' | '-' | '_' | '.' | '~' => out.push(c),
            _ if c.is_ascii_alphanumeric() => out.push(c),
            // Only letters beyond ASCII may come encoded, so that nothing hides: %2e%2e, %3F, %00.
            '%' => {
                let hex = rest
                    .get(..2)
                    .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
                if u8::from_str_radix(hex, 16).ok()?.is_ascii() {
                    return None;
                }
                out.push('%');
                out.push_str(hex);
                rest = rest.get(2..)?;
            }
            _ if c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c) => {
                out.push_str(&encode(one));
            }
            _ => return None,
        }
    }
    let first = path.split('/').next()?.to_ascii_lowercase();
    let bad = out.contains("..")
        || out.contains("//")
        || path.split('/').any(|p| p == ".")
        || first.starts_with("wp-")
        || site.closed().contains(&first.as_str());
    (!bad).then_some(out)
}

/// Percent-encodes everything but unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// An HTTP answer, whatever its status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// The `Retry-After` header as sent.
    pub retry_after: Option<String>,
    /// The `Location` header as sent.
    pub location: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// No address, no route, or the connection broke.
    NoConnection,
    /// The site could not be verified.
    NotSecure,
    TooLarge,
    BadReply,
}

/// One request, without following redirects. Dropping the future must abandon the request.
pub trait Fetch: Send + Sync {
    fn get<'a>(&'a self, ask: Ask<'a>) -> BoxFuture<'a, Result<Reply, FetchError>>;
}

/// What the screen turns into one plain line and "Try again".
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FindError {
    #[error("Type a song name first.")]
    EmptySearch,
    #[error("No internet connection.")]
    Offline,
    #[error("The lyrics site is too slow right now.")]
    TooSlow,
    #[error("The lyrics site asks us to wait {} seconds.", .retry_in.as_secs().max(1))]
    Wait { retry_in: Duration },
    #[error("The lyrics site can't answer right now.")]
    Refused { status: u16 },
    #[error("The lyrics site sent something Rhema can't read.")]
    BadAnswer,
    /// A newer search started. Nothing to show.
    #[error("Cancelled.")]
    Cancelled,
}

/// One result with words. Whether it is "In your songs" is `SongStore::songs_with_title`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The site's own number, or one made from the page's address.
    pub id: u64,
    pub site: Site,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub words: String,
    /// Named parts, each counted once.
    pub parts: usize,
}

impl Found {
    /// The words with guessed part names (SONG-124), to be corrected before saving.
    pub fn draft(&self, lines_per_slide: u8) -> Parsed {
        name_parts(&self.words, &ParseOptions::lines(lines_per_slide))
    }

    /// A new song from the corrected draft. The artist sings it but may not have written it, so
    /// the author and copyright stay empty until the operator fills them in (SONG-125).
    pub fn into_song(&self, draft: &Parsed) -> Song {
        let mut song = Song::new(&self.title, draft);
        let singer = self.artist.chars().take(limits::TITLE_CHARS).collect();
        song.credits.singer = Some(singer).filter(|s: &String| !s.is_empty());
        song
    }
}

#[derive(Default)]
struct Turn {
    /// No request to that site before this moment.
    wait_until: HashMap<Site, Instant>,
}

pub struct Finder {
    fetch: Arc<dyn Fetch>,
    /// Number of the newest search.
    newest: watch::Sender<u64>,
    /// Held for the whole request, so there is only ever one.
    turn: Mutex<Turn>,
}

impl Finder {
    pub fn new(fetch: Arc<dyn Fetch>) -> Self {
        Self {
            fetch,
            newest: watch::Sender::new(0),
            turn: Mutex::new(Turn::default()),
        }
    }

    /// Abandons the search in progress, for example when the operator closes Find online.
    pub fn cancel(&self) {
        self.newest.send_modify(|n| *n += 1);
    }

    /// Searches, cancelling any older search first: its connection is closed and its caller gets
    /// [`FindError::Cancelled`].
    pub async fn search(&self, text: &str) -> Result<Vec<Found>, FindError> {
        self.newest(async {
            let query = query(text);
            if fold(&query).is_empty() {
                return Err(FindError::EmptySearch);
            }
            self.words(&query).await
        })
        .await
    }

    /// Finds the words of one song picked from a singer's list. LRCLIB is asked first; only when
    /// it has none for that title by that singer are the song's own pages opened, one at a time,
    /// until one gives words. Cancels and is cancelled like [`Finder::search`].
    pub async fn song(&self, wanted: &Wanted) -> Result<Vec<Found>, FindError> {
        self.newest(self.pick(wanted)).await
    }

    /// Runs `work` as the newest search.
    async fn newest<T>(
        &self,
        work: impl Future<Output = Result<T, FindError>>,
    ) -> Result<T, FindError> {
        let mut me = 0;
        self.newest.send_modify(|n| {
            *n += 1;
            me = *n;
        });
        let mut newest = self.newest.subscribe();
        tokio::select! {
            biased;
            _ = newest.wait_for(|n| *n != me) => Err(FindError::Cancelled),
            r = work => r,
        }
    }

    async fn pick(&self, wanted: &Wanted) -> Result<Vec<Found>, FindError> {
        let title = fold(&wanted.title);
        if title.is_empty() {
            return Err(FindError::EmptySearch);
        }
        let mut failed = None;
        let listed = self
            .words(&query(&format!("{} {}", wanted.title, wanted.singer)))
            .await
            .unwrap_or_else(|e| {
                failed = Some(e);
                Vec::new()
            });
        let singer = name_words(&wanted.singer);
        let (mut found, others): (Vec<_>, Vec<_>) = listed
            .into_iter()
            .partition(|f| fold(&f.title) == title && !singer.is_disjoint(&name_words(&f.artist)));
        if found.is_empty() {
            for page in wanted.pages.iter().take(MAX_PAGES) {
                match self.page(wanted, page).await {
                    Ok(Some(f)) => {
                        found.push(f);
                        break;
                    }
                    Ok(None) => {}
                    Err(e) => failed = failed.or(Some(e)),
                }
            }
        }
        found.extend(others);
        match failed {
            Some(e) if found.is_empty() => Err(e),
            _ => Ok(found),
        }
    }

    async fn words(&self, query: &str) -> Result<Vec<Found>, FindError> {
        read(&self.ask(Ask::Words(query)).await?.body)
    }

    /// One song's page. The page's own title is not trusted: the song keeps the name it was
    /// picked by.
    async fn page(&self, wanted: &Wanted, page: &Page) -> Result<Option<Found>, FindError> {
        let reply = self.ask(Ask::Page(page.site, &page.path)).await?;
        let html = String::from_utf8_lossy(&reply.body);
        let words = page::words(page.site, &html).map_err(|e| match e {
            page::Problem::BotCheck => FindError::Refused {
                status: reply.status,
            },
            page::Problem::Unreadable => FindError::BadAnswer,
        })?;
        let Some(words) = words else {
            return Ok(None);
        };
        let mut found = Found {
            id: number(page),
            site: page.site,
            title: normalise(&wanted.title),
            artist: normalise(&wanted.singer),
            album: None,
            words,
            parts: 0,
        };
        found.parts = found.draft(2).groups.len();
        Ok((found.parts > 0).then_some(found))
    }

    /// One answer with status 200. A page may send us on once, to the same site.
    async fn ask(&self, ask: Ask<'_>) -> Result<Reply, FindError> {
        let reply = self.request(ask).await?;
        let moved = matches!(reply.status, 301 | 302 | 303 | 307 | 308);
        let reply = match (ask, reply.location.as_deref().filter(|_| moved)) {
            (Ask::Page(site, _), Some(to)) => {
                let path = same_site(site, to).ok_or(FindError::Refused {
                    status: reply.status,
                })?;
                self.request(Ask::Page(site, path)).await?
            }
            _ => reply,
        };
        match reply.status {
            200 => Ok(reply),
            status => Err(FindError::Refused { status }),
        }
    }

    /// One request, once every other has ended.
    async fn request(&self, ask: Ask<'_>) -> Result<Reply, FindError> {
        // Checked before anything leaves the computer.
        if ask.target().is_none() {
            return Err(FindError::BadAnswer);
        }
        let site = ask.site();
        let mut turn = self.turn.lock().await;
        if let Some(until) = turn.wait_until.get(&site) {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(FindError::Wait { retry_in: left });
            }
            turn.wait_until.remove(&site);
        }
        let reply = tokio::time::timeout(TIMEOUT, self.fetch.get(ask))
            .await
            .map_err(|_| FindError::TooSlow)?
            .map_err(|e| match e {
                FetchError::NoConnection | FetchError::NotSecure => FindError::Offline,
                FetchError::TooLarge | FetchError::BadReply => FindError::BadAnswer,
            })?;
        let asked = reply.retry_after.as_deref().and_then(wait_time);
        if reply.status != 200 && (reply.status == 429 || asked.is_some()) {
            let wait = asked.unwrap_or(DEFAULT_WAIT).min(LONGEST_WAIT);
            turn.wait_until.insert(site, Instant::now() + wait);
            return Err(FindError::Wait { retry_in: wait });
        }
        Ok(reply)
    }
}

fn query(text: &str) -> String {
    normalise(text).chars().take(MAX_QUERY_CHARS).collect()
}

/// The words of a singer's name that can tell two singers apart.
fn name_words(name: &str) -> HashSet<String> {
    const COMMON: &[&str] = &[
        "a",
        "and",
        "feat",
        "featuring",
        "ft",
        "of",
        "the",
        "with",
        "x",
    ];
    let folded = fold(name);
    let all = || folded.split(' ').filter(|w| !w.is_empty());
    let telling: HashSet<String> = all()
        .filter(|w| !COMMON.contains(w))
        .map(str::to_owned)
        .collect();
    if telling.is_empty() {
        return all().map(str::to_owned).collect();
    }
    telling
}

/// The path of a `Location` that stays on the same host over https.
fn same_site(site: Site, to: &str) -> Option<&str> {
    match to.strip_prefix("https://") {
        Some(rest) => rest.strip_prefix(site.host())?.strip_prefix('/'),
        None => to.strip_prefix('/'),
    }
}

/// A steady number for a page, which has none of its own.
fn number(page: &Page) -> u64 {
    let mark = crate::fold::mark(format!("{}/{}", page.site.host(), page.path).as_bytes());
    u64::from_str_radix(&mark, 16).unwrap_or(0)
}

/// `Retry-After`: seconds, or an HTTP date.
fn wait_time(header: &str) -> Option<Duration> {
    let header = header.trim();
    if let Ok(secs) = header.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let at = http_date(header)?;
    Some(Duration::from_secs(at.saturating_sub(now.as_secs())))
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` as Unix seconds.
fn http_date(s: &str) -> Option<u64> {
    let mut w = s.split_once(", ")?.1.split(' ');
    let day = w.next()?.parse().ok()?;
    let month = match w.next()? {
        "Jan" => time::Month::January,
        "Feb" => time::Month::February,
        "Mar" => time::Month::March,
        "Apr" => time::Month::April,
        "May" => time::Month::May,
        "Jun" => time::Month::June,
        "Jul" => time::Month::July,
        "Aug" => time::Month::August,
        "Sep" => time::Month::September,
        "Oct" => time::Month::October,
        "Nov" => time::Month::November,
        "Dec" => time::Month::December,
        _ => return None,
    };
    let year = w.next()?.parse().ok()?;
    let mut clock = w.next()?.split(':').map(str::parse::<u8>);
    let mut next = || clock.next()?.ok();
    let time = time::Time::from_hms(next()?, next()?, next()?).ok()?;
    let date = time::Date::from_calendar_date(year, month, day).ok()?;
    u64::try_from(date.with_time(time).assume_utc().unix_timestamp()).ok()
}

/// The fields used from LRCLIB's answer. Everything may be missing or null.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: Option<u64>,
    track_name: Option<String>,
    name: Option<String>,
    artist_name: Option<String>,
    album_name: Option<String>,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

/// Results with words, in the site's order, the same words by the same artist listed once.
fn read(body: &[u8]) -> Result<Vec<Found>, FindError> {
    let rows: Vec<Row> = serde_json::from_slice(body).map_err(|_| FindError::BadAnswer)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in rows.into_iter().take(100) {
        let has_words = |w: &String| !fold(w).is_empty();
        let words = r.plain_lyrics.filter(has_words).or_else(|| {
            r.synced_lyrics
                .map(|s| plain_from_synced(&s))
                .filter(has_words)
        });
        let title = normalise(&r.track_name.or(r.name).unwrap_or_default());
        let (Some(words), false) = (words, title.is_empty()) else {
            continue;
        };
        let artist = normalise(&r.artist_name.unwrap_or_default());
        if !seen.insert((fold(&title), fold(&artist), fold(&words))) {
            continue;
        }
        let mut found = Found {
            id: r.id.unwrap_or(0),
            site: Site::LrcLib,
            title,
            artist,
            album: r
                .album_name
                .map(|a| normalise(&a))
                .filter(|a| !a.is_empty()),
            words,
            parts: 0,
        };
        found.parts = found.draft(2).groups.len();
        if found.parts > 0 {
            out.push(found);
        }
    }
    Ok(out)
}
