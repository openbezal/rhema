//! Find online (SONG-121 – SONG-126): words from LRCLIB, asked directly.
//!
//! [`Finder`] holds the rules (one request at a time, 8 s, `Retry-After`, a newer search cancels
//! an older one) and [`Fetch`] is the network, so tests never need one. Everything is async and
//! must run on a tokio runtime with time enabled. Nothing is logged: a search is the operator's
//! business.

mod http;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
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

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// An HTTP answer, whatever its status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// The `Retry-After` header as sent.
    pub retry_after: Option<String>,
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

/// One search request. Dropping the future must abandon the request.
pub trait Fetch: Send + Sync {
    fn get<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Reply, FetchError>>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub site: Site,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub title: String,
    pub singer: String,
    pub pages: Vec<Page>,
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
    pub id: u64,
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
    /// No request before this moment.
    wait_until: Option<Instant>,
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
        let mut me = 0;
        self.newest.send_modify(|n| {
            *n += 1;
            me = *n;
        });
        let query: String = normalise(text).chars().take(MAX_QUERY_CHARS).collect();
        if fold(&query).is_empty() {
            return Err(FindError::EmptySearch);
        }
        let mut newest = self.newest.subscribe();
        tokio::select! {
            biased;
            _ = newest.wait_for(|n| *n != me) => Err(FindError::Cancelled),
            r = self.ask(&query) => r,
        }
    }

    pub async fn song(&self, w: &Wanted) -> Result<Vec<Found>, FindError> {
        self.search(&format!("{} {}", w.title, w.singer)).await
    }

    async fn ask(&self, query: &str) -> Result<Vec<Found>, FindError> {
        let mut turn = self.turn.lock().await;
        if let Some(until) = turn.wait_until {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(FindError::Wait { retry_in: left });
            }
            turn.wait_until = None;
        }
        let reply = tokio::time::timeout(TIMEOUT, self.fetch.get(query))
            .await
            .map_err(|_| FindError::TooSlow)?
            .map_err(|e| match e {
                FetchError::NoConnection | FetchError::NotSecure => FindError::Offline,
                FetchError::TooLarge | FetchError::BadReply => FindError::BadAnswer,
            })?;
        match reply.status {
            200 => read(&reply.body),
            status => {
                let asked = reply.retry_after.as_deref().and_then(wait_time);
                if status == 429 || asked.is_some() {
                    let wait = asked.unwrap_or(DEFAULT_WAIT).min(LONGEST_WAIT);
                    turn.wait_until = Some(Instant::now() + wait);
                    return Err(FindError::Wait { retry_in: wait });
                }
                Err(FindError::Refused { status })
            }
        }
    }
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
