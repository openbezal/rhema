//! Reading mode, Follow the reading and voice navigation (DET-80 – DET-95).

use rhema_core::canon;
use rhema_core::{Passage, PassageRef, TranslationCode, VerseLookup};

use crate::clock::Millis;
use crate::text::{self, Tok};

/// Reading-match buffer bound (DET-82).
pub const BUFFER_BYTES: usize = 8 * 1024;
/// Expecting chapter/verse window (DET-94).
pub const EXPECT_MS: Millis = 10_000;

/// Words that carry no signal for reading matches (negations are kept).
const STOP: &[&str] = &[
    "a", "an", "the", "and", "or", "of", "to", "in", "on", "at", "for", "with", "is", "are", "was",
    "were", "be", "been", "i", "you", "he", "she", "it", "we", "they", "me", "him", "her", "us",
    "them", "my", "your", "his", "its", "our", "their", "this", "that", "these", "those", "so",
    "as", "by", "from", "up", "out", "into", "then", "than", "there", "unto", "shall", "hath",
    "had", "have", "has", "do", "did", "which", "who", "but", "all", "ye", "thou", "thee", "thy",
    "upon", "also", "even", "said", "say", "um", "uh", "oh", "yeah", "okay", "now", "if", "when",
    "what",
];

pub(crate) fn content_words(text: &str) -> Vec<String> {
    text::words(text)
        .into_iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .collect()
}

/// Why the reading cursor moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvanceCause {
    /// The preacher started reading the verse (DET-81).
    Follow,
    /// A spoken navigation command (DET-90 – DET-94).
    Voice,
}

/// What reading mode asks the presentation layer to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadingEvent {
    /// Move to this verse (Follow/Auto matrix applies, DET-77). Never queued (DET-86).
    Advance {
        passage: Passage,
        cause: AdvanceCause,
    },
    /// Cursor staged on verse 1 of a new chapter; nothing is presented (DET-92).
    Staged { passage: Passage },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    Chapter,
    Verse,
}

#[derive(Clone, Debug)]
struct State {
    book: u8,
    chapter: u16,
    /// Last verse reached; 0 when staged before verse 1.
    cursor: u16,
    last_match: Millis,
    paused: bool,
    last_target: Option<PassageRef>,
}

/// Reading-mode state, owned by the detection actor.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    state: Option<State>,
    buffer: String,
    /// Words of an utterance already used by an advance on one of its partials.
    consumed: Option<(u64, usize)>,
    expect: Option<(Expect, Millis)>,
}

/// Inputs reading mode needs from the actor.
pub struct Env<'a> {
    pub bible: &'a dyn VerseLookup,
    pub primary: &'a TranslationCode,
    pub now: Millis,
    pub timeout_ms: Millis,
}

impl Env<'_> {
    fn exists(&self, book: u8, chapter: u16, verse: u16) -> bool {
        PassageRef::new(book, chapter, verse)
            .is_some_and(|r| self.bible.text(self.primary, r).is_some())
    }
}

impl Reading {
    /// Current reading position (book, chapter, verse; verse 1 when staged).
    pub fn position(&self) -> Option<PassageRef> {
        self.state.as_ref().map(|s| PassageRef {
            book: s.book,
            chapter: s.chapter,
            verse: s.cursor.max(1),
        })
    }
    pub fn is_paused(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.paused)
    }
    pub fn book(&self) -> Option<u8> {
        self.state.as_ref().map(|s| s.book)
    }
    pub fn buffered_bytes(&self) -> usize {
        self.buffer.len()
    }

    /// DET-80: start (or restart) on a passage; the cursor goes to its last verse.
    pub fn start(&mut self, p: Passage, now: Millis) {
        self.state = Some(State {
            book: p.book,
            chapter: p.chapter,
            cursor: p.end,
            last_match: now,
            paused: false,
            last_target: Some(p.last()),
        });
        self.buffer.clear();
        self.consumed = None;
    }

    /// Move the cursor without emitting (a direct card already presents the verse).
    pub fn sync_to(&mut self, p: Passage, now: Millis) {
        if let Some(s) = &mut self.state
            && s.book == p.book
            && s.chapter == p.chapter
        {
            s.cursor = p.end;
            s.last_match = now;
            s.paused = false;
            s.last_target = Some(p.last());
            self.buffer.clear();
        }
    }

    fn check_pause(&mut self, env: &Env<'_>) {
        if let Some(s) = &mut self.state
            && env.now.saturating_sub(s.last_match) >= env.timeout_ms
        {
            s.paused = true;
        }
    }

    fn advance_to(
        &mut self,
        r: PassageRef,
        cause: AdvanceCause,
        env: &Env<'_>,
    ) -> Option<ReadingEvent> {
        let s = self.state.as_mut()?;
        s.chapter = r.chapter;
        s.cursor = r.verse;
        s.last_match = env.now;
        s.paused = false;
        if s.last_target == Some(r) && cause == AdvanceCause::Follow {
            return None;
        }
        s.last_target = Some(r);
        self.buffer.clear();
        Some(ReadingEvent::Advance {
            passage: Passage::verse(r),
            cause,
        })
    }

    /// Follow the reading on a partial or final (DET-81). `words_in` are the utterance's words.
    pub fn follow(
        &mut self,
        utt: u64,
        utterance: &str,
        is_final: bool,
        env: &Env<'_>,
    ) -> Option<ReadingEvent> {
        self.check_pause(env);
        let all = text::words(utterance);
        let skip = match self.consumed {
            Some((u, n)) if u == utt => n.min(all.len()),
            _ => 0,
        };
        let fresh = all[skip..].join(" ");
        let s = self.state.as_ref()?;
        if s.paused {
            if is_final {
                self.push(&fresh);
            }
            return None;
        }
        let (book, chapter, cursor) = (s.book, s.chapter, s.cursor);
        let recent = format!("{} {}", text::tail_bytes(&self.buffer, 2048), fresh);
        let heard = content_words(&recent);
        let raw = text::words(&recent);
        let raw_tail = &raw[raw.len().saturating_sub(40)..];
        for step in 1..=2u16 {
            let Some(r) = PassageRef::new(book, chapter, cursor + step) else {
                continue;
            };
            let Some(verse_text) = env.bible.text(env.primary, r) else {
                continue;
            };
            if opens_with(&text::words(&verse_text), raw_tail)
                || matches(&content_words(&verse_text), &heard)
            {
                let ev = self.advance_to(r, AdvanceCause::Follow, env);
                if is_final {
                    self.consumed = None;
                } else {
                    self.consumed = Some((utt, all.len()));
                }
                return ev;
            }
        }
        if is_final {
            self.push(&fresh);
            if self.consumed.is_some_and(|(u, _)| u == utt) {
                self.consumed = None;
            }
        }
        None
    }

    fn push(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if !self.buffer.is_empty() {
            self.buffer.push(' ');
        }
        self.buffer.push_str(s);
        if self.buffer.len() > BUFFER_BYTES {
            self.buffer = text::tail_bytes(&self.buffer, BUFFER_BYTES).to_owned();
        }
    }

    /// Voice navigation on a final (DET-90 – DET-95). Returns `Some` when the utterance was a
    /// navigation command (even one that did not move).
    pub fn navigate(&mut self, toks: &[Tok], env: &Env<'_>) -> Option<Option<ReadingEvent>> {
        self.check_pause(env);
        let words: Vec<&str> = toks.iter().filter_map(Tok::word).collect();
        let only_words = toks
            .iter()
            .all(|t| matches!(t, Tok::Word { .. } | Tok::Stop | Tok::Comma));
        let whole = if only_words {
            words.join(" ")
        } else {
            String::new()
        };
        let expect = self
            .expect
            .take()
            .filter(|(_, at)| env.now.saturating_sub(*at) <= EXPECT_MS)
            .map(|(e, _)| e);
        // Arm ExpectingChapter / ExpectingVerse.
        let last = toks
            .iter()
            .rev()
            .find(|t| !matches!(t, Tok::Stop | Tok::Comma));
        match last.and_then(Tok::word) {
            Some("chapter") => self.expect = Some((Expect::Chapter, env.now)),
            Some("verse" | "verses") => self.expect = Some((Expect::Verse, env.now)),
            _ => {}
        }
        let s = self.state.as_ref()?;
        let (book, chapter, cursor) = (s.book, s.chapter, s.cursor);
        let chapters = canon::book(book).map_or(0, |b| b.chapters);
        let verse_ev = |me: &mut Self, ch: u16, v: u16| -> Option<ReadingEvent> {
            if env.exists(book, ch, v) {
                me.advance_to(
                    PassageRef {
                        book,
                        chapter: ch,
                        verse: v,
                    },
                    AdvanceCause::Voice,
                    env,
                )
            } else {
                None // DET-95: hold the current position
            }
        };
        let stage = |me: &mut Self, ch: u16| -> Option<ReadingEvent> {
            if ch == chapter || ch == 0 || ch > chapters || !env.exists(book, ch, 1) {
                return None;
            }
            let st = me.state.as_mut()?;
            st.chapter = ch;
            st.cursor = 0;
            st.last_match = env.now;
            st.paused = false;
            st.last_target = None;
            me.buffer.clear();
            Some(ReadingEvent::Staged {
                passage: Passage::verse(PassageRef {
                    book,
                    chapter: ch,
                    verse: 1,
                }),
            })
        };
        match whole.as_str() {
            "next verse" | "next" => return Some(verse_ev(self, chapter, cursor + 1)),
            "previous verse" | "go back" => {
                return Some(if cursor > 1 {
                    verse_ev(self, chapter, cursor - 1)
                } else {
                    None
                });
            }
            "next chapter" => {
                return Some(if chapter < chapters {
                    stage(self, chapter + 1)
                } else {
                    None
                });
            }
            "previous chapter" => {
                return Some(if chapter > 1 {
                    stage(self, chapter - 1)
                } else {
                    None
                });
            }
            _ => {}
        }
        let num = |i: usize| {
            toks.get(i)
                .and_then(Tok::num)
                .filter(|v| (1..=999).contains(v))
                .map(|v| v as u16)
        };
        let is_verse = |i: usize| {
            toks.get(i)
                .and_then(Tok::word)
                .is_some_and(|w| w == "verse" || w == "verses")
        };
        let skip_verse = |mut i: usize| {
            while is_verse(i) || toks.get(i) == Some(&Tok::Comma) {
                i += 1;
            }
            i
        };
        // "chapter N [verse M]"
        if let Some(i) = toks.iter().position(|t| t.is_word("chapter"))
            && let Some(c) = num(i + 1)
        {
            let j = (i + 2..toks.len().min(i + 17)).find(|&j| is_verse(j));
            if let Some(v) = j.map(skip_verse).and_then(num) {
                return Some(verse_ev(self, c, v));
            }
            return Some(stage(self, c));
        }
        // "N verse M"
        for i in 0..toks.len() {
            if let Some(c) = num(i)
                && is_verse(i + 1)
                && let Some(v) = num(skip_verse(i + 1))
            {
                return Some(verse_ev(self, c, v));
            }
        }
        // "verse N" anywhere, stutter-tolerant.
        for i in 0..toks.len() {
            if is_verse(i) && (i == 0 || !is_verse(i - 1)) {
                let j = skip_verse(i);
                if let Some(v) = num(j) {
                    return Some(verse_ev(self, chapter, v));
                }
            }
        }
        // Bare numbers only while armed.
        let nums: Vec<u16> = (0..toks.len()).filter_map(num).collect();
        let bare = toks
            .iter()
            .all(|t| matches!(t, Tok::Num { .. } | Tok::Stop | Tok::Comma));
        if bare && !nums.is_empty() {
            match (expect, nums.as_slice()) {
                (Some(Expect::Chapter), [c, v]) => return Some(verse_ev(self, *c, *v)),
                (Some(Expect::Chapter), [c]) => return Some(stage(self, *c)),
                (Some(Expect::Verse), [v]) => return Some(verse_ev(self, chapter, *v)),
                _ => {}
            }
        }
        None
    }
}

/// The verse's first 4 words heard consecutively ("He that believeth on").
fn opens_with(verse: &[String], heard: &[String]) -> bool {
    verse.len() >= 4 && heard.windows(4).any(|w| w == &verse[..4])
}

/// DET-81: the verse's first 4 content words heard in order, or ≥ 0.40 of its distinct content
/// words heard (at least 3, or all of a shorter verse), within a window of recent speech.
fn matches(verse: &[String], heard: &[String]) -> bool {
    if verse.is_empty() || heard.is_empty() {
        return false;
    }
    let window_len = (verse.len() * 2).max(12);
    let window = &heard[heard.len().saturating_sub(window_len)..];
    let k = verse.len().min(4);
    let mut it = window.iter();
    if verse[..k].iter().all(|w| it.any(|h| h == w)) {
        return true;
    }
    let mut distinct: Vec<&String> = verse.iter().collect();
    distinct.sort();
    distinct.dedup();
    let hit = distinct.iter().filter(|w| window.contains(w)).count();
    let need = if distinct.len() < 3 {
        distinct.len()
    } else {
        3
    };
    hit >= need && hit as f32 >= 0.40 * distinct.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        content_words(s)
    }

    #[test]
    fn opening_words_trigger() {
        let v = w("For God sent not his Son into the world to condemn the world");
        assert!(matches(&v, &w("For God sent not his Son")));
        assert!(!matches(&v, &w("God is good all the time")));
    }
}
