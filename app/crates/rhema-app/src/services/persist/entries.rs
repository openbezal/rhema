//! `Core` contents as journal entries, and back again for "Continue session".

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use rhema_core::feeds::{Card, ParaphraseLimits};
use rhema_core::{
    CardIn, ClearMode, Core, LiveContent, Millis, Passage, QueueOrigin, SavedCard, SavedSession, Score,
    Segment, TranslationCode, VerseRef,
};
use rhema_store::clock;
use rhema_store::documents::{
    DetectionEntry, LiveAction, LiveLogEntry, QueueEntry, QueueSource, ScoreKind, SuggestionEntry,
};
use rhema_store::journal::{self, EventKind, SessionContent};
use rhema_ui::BibleView;
use serde::Serialize;
use serde_json::Value;

/// Turns feed times into wall-clock times.
#[derive(Clone, Copy)]
pub struct Clock {
    now: Millis,
    wall: SystemTime,
}

impl Clock {
    pub fn at(now: Millis) -> Self {
        Self { now, wall: SystemTime::now() }
    }

    fn stamp(self, at: Millis) -> String {
        let ago = Duration::from_millis(self.now.0.saturating_sub(at.0));
        clock::rfc3339(self.wall.checked_sub(ago).unwrap_or(self.wall))
    }
}

pub fn segment(s: &Segment) -> journal::Segment {
    let ms = |v: u64| i64::try_from(v).ok();
    journal::Segment {
        audio_start_ms: ms(s.start_ms),
        audio_end_ms: ms(s.end_ms),
        wall_at: clock::now(),
        text: s.text.to_string(),
        confidence: None,
    }
}

fn json<T: Serialize>(v: &T) -> Value {
    // Plain structs of strings and numbers; the journal counts a `null` as unreadable.
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn reference(code: &TranslationCode, p: Passage) -> (VerseRef, Option<u16>) {
    let r = VerseRef { translation: code.clone(), passage: p.first() };
    (r, (p.end > p.start).then_some(p.end))
}

fn text(core: &Core, bible: &dyn BibleView, p: Passage) -> String {
    let verses: Vec<Arc<str>> = p.verses().filter_map(|r| bible.text(&core.primary, r)).collect();
    verses.join(" ")
}

pub fn queue(core: &Core, bible: &dyn BibleView, clock: Clock) -> Value {
    let list: Vec<QueueEntry> = core
        .queue
        .iter()
        .map(|q| {
            let (reference, end) = reference(&core.primary, q.passage);
            QueueEntry {
                reference,
                end,
                book_label: rhema_ui::bible::book_name(bible, &core.primary, &core.book_names, q.passage.book),
                text: text(core, bible, q.passage),
                source: match q.origin {
                    QueueOrigin::Manual => QueueSource::Manual,
                    QueueOrigin::Direct => QueueSource::Direct,
                    QueueOrigin::Paraphrase => QueueSource::Suggestion,
                },
                added_at: clock.stamp(q.added_at),
            }
        })
        .collect();
    json(&list)
}

fn score(c: &Card, kind: ScoreKind) -> (ScoreKind, Option<f64>) {
    match c.score {
        Score::Confidence(v) => (kind, Some(f64::from(v) / 1000.0)),
        Score::Keyword => (ScoreKind::FtsRank, None),
    }
}

pub fn direct(core: &Core, bible: &dyn BibleView, clock: Clock) -> Value {
    let list: Vec<DetectionEntry> = core
        .feeds
        .direct
        .iter()
        .map(|c| {
            let (score_kind, score) = score(c, ScoreKind::Reference);
            DetectionEntry {
                reference: reference(&core.primary, c.passage).0,
                text: text(core, bible, c.passage),
                score_kind,
                score,
                detected_at: clock.stamp(c.last_at),
                transcript_seq: None,
            }
        })
        .collect();
    json(&list)
}

pub fn paraphrases(core: &Core, bible: &dyn BibleView, clock: Clock) -> Value {
    let list: Vec<SuggestionEntry> = core
        .feeds
        .paraphrases
        .iter()
        .map(|c| {
            let (score_kind, score) = score(c, ScoreKind::Hybrid);
            SuggestionEntry {
                reference: reference(&core.primary, c.passage).0,
                text: text(core, bible, c.passage),
                score_kind,
                score,
                first_seen_at: clock.stamp(c.first_at),
                last_seen_at: clock.stamp(c.last_at),
            }
        })
        .collect();
    json(&list)
}

/// What the congregation can see, as the service record keeps it: a song counts once, not per slide.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnScreen {
    Verse(TranslationCode, Passage),
    Song(std::sync::Arc<str>),
}
pub type Shown = Option<OnScreen>;

pub fn shown(core: &Core) -> Shown {
    match &core.on_screen().content {
        LiveContent::Scripture { passage, primary, .. } if core.on_air && !core.black => {
            Some(OnScreen::Verse(primary.clone(), *passage))
        }
        LiveContent::Song(cue) if core.on_air && !core.black => Some(OnScreen::Song(cue.title.clone())),
        _ => None,
    }
}

pub fn live(core: &Core, shown: &Shown) -> (EventKind, Value) {
    let at = clock::now();
    if let Some(OnScreen::Song(title)) = shown {
        let e = LiveLogEntry { at, action: LiveAction::Present, reference: None, end: None, song: Some(title.to_string()), clear_mode: None };
        return (EventKind::LivePresent, json(&e));
    }
    if let Some(OnScreen::Verse(primary, passage)) = shown {
        let (r, end) = reference(primary, *passage);
        let e = LiveLogEntry { at, action: LiveAction::Present, reference: Some(r), end, song: None, clear_mode: None };
        return (EventKind::LivePresent, json(&e));
    }
    let clear_mode = match &core.on_screen().content {
        _ if core.black => Some("black"),
        LiveContent::Cleared(ClearMode::Transparent) => Some("transparent"),
        LiveContent::Cleared(ClearMode::Black) => Some("black"),
        LiveContent::Cleared(ClearMode::Background) => Some("background"),
        // Still loaded, but off air.
        LiveContent::Scripture { .. } | LiveContent::Song(_) => None,
    };
    let e = LiveLogEntry {
        at,
        action: LiveAction::Clear,
        reference: None,
        end: None,
        song: None,
        clear_mode: clear_mode.map(Into::into),
    };
    (EventKind::LiveClear, json(&e))
}

/// The session as `Core` takes it back, on a clock that starts with the session, and that clock's
/// reading now.
pub fn restore(c: &SessionContent, wall: SystemTime) -> (SavedSession, u64) {
    let started = clock::parse_rfc3339(&c.session.started_at).unwrap_or(wall);
    let since = |t: SystemTime| {
        let d = t.duration_since(started).unwrap_or_default();
        u64::try_from(d.as_millis()).unwrap_or(0)
    };
    let now = since(wall);
    let feed = |s: &str| Millis(clock::parse_rfc3339(s).map_or(now, since).min(now));
    let whole = |r: &VerseRef, end: Option<u16>| {
        end.and_then(|e| Passage::range(r.passage, e)).unwrap_or_else(|| Passage::verse(r.passage))
    };
    let card = |r: &VerseRef, score: Option<f64>| CardIn {
        passage: Passage::verse(r.passage),
        score: score.map_or(Score::Keyword, |v| Score::Confidence((v.clamp(0.0, 1.0) * 1000.0).round() as u16)),
        heard: None,
        reason: None,
    };
    let newest = c.transcript.len() as u64;
    let transcript = c
        .transcript
        .iter()
        .zip(0u64..)
        .map(|(t, i)| {
            let start_ms = t.audio_start_ms.and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
            Segment {
                // Counted down from the top, where no live utterance id reaches.
                utterance: u64::MAX - (newest - i),
                text: t.text.as_str().into(),
                start_ms,
                end_ms: start_ms,
                replayed: false,
            }
        })
        .collect();
    let queue = c
        .queue
        .iter()
        .map(|q| {
            let origin = match q.source {
                QueueSource::Direct => QueueOrigin::Direct,
                QueueSource::Suggestion => QueueOrigin::Paraphrase,
                QueueSource::Manual | QueueSource::Upcoming => QueueOrigin::Manual,
            };
            (whole(&q.reference, q.end), origin, feed(&q.added_at))
        })
        .collect();
    let direct = c
        .detections
        .iter()
        .map(|d| {
            let at = feed(&d.detected_at);
            SavedCard { card: card(&d.reference, d.score), first_at: at, last_at: at }
        })
        .collect();
    let paraphrases = c
        .suggestions
        .iter()
        .map(|s| SavedCard {
            card: card(&s.reference, s.score),
            first_at: feed(&s.first_seen_at),
            // Paraphrases leave the list a minute after they were last heard; the restart was not
            // the congregation's fault, so that minute starts again.
            last_at: Millis(now),
        })
        .collect();
    (SavedSession { transcript, queue, direct, paraphrases }, now)
}

pub fn limits(capacity: u32, retain_ms: u32) -> ParaphraseLimits {
    ParaphraseLimits {
        capacity: (capacity as usize).clamp(1, 100),
        retain_ms: u64::from(retain_ms).max(1_000),
    }
}

#[cfg(test)]
mod song_record {
    use std::sync::Arc;

    use rhema_core::{CueKey, SongCue};

    use super::*;

    #[test]
    fn a_song_is_recorded_once_by_title_and_never_as_a_clear() {
        let mut core = Core::new(TranslationCode::new("KJV").unwrap());
        core.on_air = true;
        let slide = |n: u16| {
            LiveContent::Song(Arc::new(SongCue {
                key: CueKey(n.to_string().into()),
                item: 0,
                chip: n,
                title: "A song".into(),
                group: "Verse".into(),
                words: "words".into(),
                caption: None,
                number: n,
                total: 2,
                sung: true,
            }))
        };
        core.live.content = slide(1);
        let first = shown(&core);
        let (kind, entry) = live(&core, &first);
        assert_eq!((kind, entry["song"].as_str()), (EventKind::LivePresent, Some("A song")));
        core.live.content = slide(2);
        assert_eq!(shown(&core), first, "the next slide is the same song");
        core.black = true;
        assert_eq!(live(&core, &shown(&core)).0, EventKind::LiveClear);
    }
}
