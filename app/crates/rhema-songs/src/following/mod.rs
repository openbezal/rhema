//! Follows a song by the words being sung (SONG-142 – SONG-149).
//!
//! [`Follower`] is given the slides of one song in running order, which of them is on screen, and
//! the transcript as it comes in. It answers with the slide that should be on screen, or nothing.
//! It has no clock, screen or microphone.
//!
//! How it works: every place between two words of the song has a score, "the singers are here". Each
//! word heard moves the scores along the song: a word that fits the next one of the song adds to
//! the score, one that does not takes a little from all of them. Going on in order is free; going
//! back, repeating and jumping cost, the unusual more than the usual. So a line that comes several
//! times is taken for the nearest one, a few wrong words change nothing, and talking leaves the
//! place where it was. The slide of the best place is the one to show; near the end of a slide it
//! is already the next one.
//!
//! Unfinished text is scored again from the last finished text each time it changes, so a word that
//! is later corrected leaves no trace.

mod sound;

#[cfg(test)]
mod measure;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::fold::fold;
use sound::{ALIKE, Heard};

/// One slide of the song.
#[derive(Clone, Copy, Debug)]
pub struct Slide<'a> {
    /// Lines joined with `\n`.
    pub words: &'a str,
    /// False for a title, an instrumental and the like: shown, but nobody sings it.
    pub sung: bool,
    /// It begins a verse, a chorus and so on: where singers go back to.
    pub begins_part: bool,
}

/// How sure the follower is of its place, for the operator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// No words are coming in: the song has not begun, or only the band is playing.
    #[default]
    Waiting,
    Following,
    /// The words heard do not fit well.
    Unsure,
    /// They have not fitted for a good while.
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// On in order.
    Next,
    /// Forward, over something that was left out.
    Ahead,
    /// To an earlier slide.
    Back,
}

/// The slide that should be on screen now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub slide: usize,
    pub kind: Kind,
    /// 0–1.
    pub confidence: f32,
}

// ---- Scores. A word that fits is worth its weight, at most 1. ----

/// Words so common that hearing one says little about the place.
const COMMON: &[&str] = &[
    "a", "all", "am", "and", "are", "as", "at", "be", "but", "by", "for", "from", "has", "have", "he", "his", "i", "im", "in", "is", "it", "its", "me", "my", "no", "of", "oh", "on",
    "our", "so", "that", "the", "their", "they", "this", "to", "us", "was", "we", "were", "who", "will", "with", "you", "your", "youre", "yeah",
];
const COMMON_WEIGHT: f32 = 0.35;
/// Heard, but not in the song here.
const EXTRA: f32 = 0.5;
/// Heard as something else entirely.
const REPLACED: f32 = 0.55;
/// In the song, but not heard; for each word of weight 1.
const MISSED: f32 = 0.4;
const MISSED_AT_MOST: usize = 7;
/// Costs of not going on in order.
const REPEAT: f32 = 1.8;
const NEXT_PART: f32 = 1.5;
const BACK: f32 = 2.6;
const AHEAD: f32 = 3.2;
/// Added when it is not the start of a part, again when not of a slide, and again when not of a line.
const NOT_AT_START: f32 = 0.8;
/// What an operator's move takes from every place but the one shown.
const OPERATOR: f32 = 3.0;
const FLOOR: f32 = -12.0;

// ---- When to move. ----

/// How much one word changes [`Trail::fit`], and what is needed to move.
const RECENT: f32 = 0.25;
const FITS: f32 = 0.5;
const JUMP_FITS: f32 = 0.6;

/// Weight heard in a row before going on in order.
const GO_ON: f32 = 1.5;
/// The same after a jump, and how far it must be ahead of every other explanation.
const JUMP: f32 = 2.6;
const JUMP_WORDS: u8 = 3;
const JUMP_LEAD: f32 = 0.7;
/// Going back this soon after a move needs [`JUMP_SOON`].
const SOON_MS: u64 = 2_000;
const JUMP_SOON: f32 = 4.0;
/// After an operator's move, how long words from elsewhere are ignored, and what they need then.
const OPERATOR_MS: u64 = 6_000;
const JUMP_OPERATOR: f32 = 3.5;

/// How far ahead of the words heard the screen should be: they arrive about a second late.
const AHEAD_S: f32 = 1.0;
const USUAL_PACE: f32 = 2.0;
/// A long unfinished text is scored over its last words only.
const LONGEST: usize = 48;

/// Scores this close are as good as the same.
const NEAR_TIE: f32 = 0.5;

/// No words for this long: only music.
const QUIET_MS: u64 = 6_000;
const UNSURE: (u32, u64) = (5, 4_000);
const LOST: (u32, u64) = (16, 12_000);

#[derive(Debug)]
struct Word {
    /// In [`Song::vocabulary`].
    id: usize,
    slide: usize,
    weight: f32,
    starts_slide: bool,
    starts_line: bool,
    /// Words after this one on its slide.
    left: usize,
    /// How many words its line has, if it is the last line of the slide.
    last_line: Option<usize>,
}

#[derive(Debug)]
struct Song {
    words: Vec<Word>,
    vocabulary: Vec<Heard>,
    /// `missed[i]`: the cost of missing every word before the i-th.
    missed: Vec<f32>,
    /// Slides with the same words have the same number, so moving between them is not a jump.
    same: Vec<usize>,
    sung: Vec<bool>,
    /// The number of the part each slide is in, and whether it begins it.
    part: Vec<(usize, bool)>,
    /// Where each slide's words begin; for one that is not sung, where the next one's do.
    begins: Vec<usize>,
}

impl Song {
    fn new(slides: &[Slide]) -> Self {
        let mut ids: HashMap<String, usize> = HashMap::new();
        let mut texts: HashMap<String, usize> = HashMap::new();
        let mut song = Song { words: Vec::new(), vocabulary: Vec::new(), missed: vec![0.0], same: Vec::new(), sung: Vec::new(), part: Vec::new(), begins: Vec::new() };
        for (at, slide) in slides.iter().enumerate() {
            song.begins.push(song.words.len());
            let begins = slide.begins_part || at == 0;
            let part = song.part.last().map_or(0, |p| p.0) + usize::from(begins);
            song.part.push((part, begins));
            let lines: Vec<Vec<String>> = slide.words.lines().map(|l| fold(l).split_whitespace().map(str::to_owned).collect::<Vec<_>>()).filter(|l| !l.is_empty()).collect();
            let fresh = texts.len();
            song.same.push(*texts.entry(fold(slide.words)).or_insert(fresh));
            song.sung.push(slide.sung && !lines.is_empty());
            if !slide.sung {
                continue;
            }
            let mut left: usize = lines.iter().map(Vec::len).sum();
            let last = lines.len().saturating_sub(1);
            for (n, line) in lines.iter().enumerate() {
                for (w, word) in line.iter().enumerate() {
                    left -= 1;
                    let fresh = song.vocabulary.len();
                    let id = *ids.entry(word.clone()).or_insert(fresh);
                    if id == fresh {
                        song.vocabulary.push(Heard::new(word));
                    }
                    let weight = weight(word);
                    song.missed.push(song.missed[song.missed.len() - 1] + MISSED * weight);
                    song.words.push(Word { id, slide: at, weight, starts_slide: n == 0 && w == 0, starts_line: w == 0, left, last_line: (n == last).then_some(line.len()) });
                }
            }
        }
        song
    }

    /// The sung slide after this one.
    fn after(&self, slide: usize) -> Option<usize> {
        (slide + 1..self.sung.len()).find(|&i| self.sung[i])
    }
}

fn weight(folded: &str) -> f32 {
    if COMMON.contains(&folded) { COMMON_WEIGHT } else { 1.0 }
}

/// The best way to have come to a place.
#[derive(Clone, Copy, Debug)]
struct Trail {
    /// How well the last few words fitted, 0–1. Common words count for less.
    fit: f32,
    /// Weight and number of the words that fitted since the last jump.
    weight: f32,
    words: u8,
    /// It began with a jump, not where the operator or the song put it.
    jumped: bool,
}

impl Default for Trail {
    fn default() -> Self {
        Self { fit: 0.5, weight: 0.0, words: 0, jumped: false }
    }
}

impl Trail {
    /// `weight` is the heard word's.
    fn miss(self, weight: f32) -> Self {
        Self { fit: self.fit * (1.0 - RECENT * weight), ..self }
    }
    fn hit(self, weight: f32, worth: f32) -> Self {
        Self { fit: self.fit + (1.0 - self.fit) * RECENT * weight, weight: self.weight + worth, words: self.words.saturating_add(1), ..self }
    }
}

/// `score[i]`: the i-th word is the next to be sung.
#[derive(Clone, Debug)]
struct Places {
    score: Vec<f32>,
    trail: Vec<Trail>,
    /// Taken off every score so far, to keep the best at 0.
    taken: f32,
}

impl Places {
    fn best(&self) -> usize {
        let mut best = 0;
        for (i, s) in self.score.iter().enumerate() {
            if *s > self.score[best] {
                best = i;
            }
        }
        best
    }
}

/// See the [module](self).
#[derive(Debug)]
pub struct Follower {
    song: Song,
    shown: usize,
    /// After everything that is final.
    places: Places,
    /// The unfinished text, and how many of its words were heard before the operator moved.
    open: Option<(u64, Vec<String>)>,
    skip: usize,
    /// The last text that was finished.
    done: Option<u64>,
    /// When the operator moved, and from which slide, until the singers are heard there.
    operator: Option<(u64, usize)>,
    moved_at: Option<u64>,
    /// A jump seen once, waiting to be seen again.
    likely: Option<usize>,
    /// Words a second.
    pace: f32,
    heard_at: Option<u64>,
    fitted_at: u64,
    /// Words since they last fitted.
    unfitting: u32,
    alike: HashMap<String, Vec<f32>>,
}

impl Follower {
    /// Begins with `shown` on screen, put there by the operator at `now` (ms).
    pub fn new(slides: &[Slide], shown: usize, now: u64) -> Self {
        let song = Song::new(slides);
        let n = song.words.len() + 1;
        let mut f = Self {
            shown,
            places: Places { score: vec![0.0; n], trail: vec![Trail::default(); n], taken: 0.0 },
            song,
            open: None,
            skip: 0,
            done: None,
            operator: None,
            moved_at: None,
            likely: None,
            pace: USUAL_PACE,
            heard_at: None,
            fitted_at: now,
            unfitting: 0,
            alike: HashMap::new(),
        };
        f.operator_moved(shown, now);
        f.operator = None;
        f
    }

    pub fn shown(&self) -> usize {
        self.shown
    }

    /// The operator put a slide on screen: the singers are taken to be about to begin it.
    pub fn operator_moved(&mut self, slide: usize, now: u64) {
        let from = std::mem::replace(&mut self.shown, slide);
        self.settle();
        let at = self.song.begins.get(slide).copied().unwrap_or(0);
        for (i, s) in self.places.score.iter_mut().enumerate() {
            *s = if i == at { 0.0 } else { (s.min(0.0) - OPERATOR).max(FLOOR) };
        }
        self.places.trail.fill(Trail::default());
        self.operator = Some((now, from));
        self.likely = None;
        self.unfitting = 0;
        self.fitted_at = now;
    }

    /// The slide of a [`Move`] is now on screen.
    pub fn moved(&mut self, slide: usize, now: u64) {
        self.shown = slide;
        self.moved_at = Some(now);
        self.likely = None;
    }

    /// New text: `utterance` counts up, and the same one comes again and again until it is final.
    /// `start_ms` and `end_ms` are when it was sung, `now` is when it came.
    pub fn heard(&mut self, utterance: u64, text: &str, is_final: bool, (start_ms, end_ms): (u64, u64), now: u64) -> Option<Move> {
        if self.done.is_some_and(|d| utterance <= d) || self.song.words.is_empty() {
            return None;
        }
        let words: Vec<String> = fold(text).split_whitespace().map(str::to_owned).collect();
        if self.open.as_ref().is_some_and(|(u, _)| *u != utterance) {
            self.finish();
        }
        let before = self.open.as_ref().map_or(0, |(_, w)| w.len());
        let same = self.open.as_ref().is_some_and(|(_, w)| *w == words);
        if words.len() > before {
            self.heard_at = Some(now);
        }
        let new = words.len().saturating_sub(before) as u32;
        if is_final && words.len() >= 4 && end_ms > start_ms + 1_000 {
            let pace = words.len() as f32 / ((end_ms - start_ms) as f32 / 1000.0);
            self.pace = 0.5 * self.pace + 0.5 * pace.clamp(0.5, 5.0);
        }
        self.open = Some((utterance, words));
        let places = self.score(!is_final);
        let out = self.decide(&places, new, is_final, same, now);
        if is_final {
            self.places = places;
            self.open = None;
            self.skip = 0;
            self.done = Some(utterance);
        }
        out
    }

    pub fn state(&self, now: u64) -> State {
        let since = now.saturating_sub(self.fitted_at);
        let Some(heard_at) = self.heard_at else { return State::Waiting };
        if self.unfitting >= LOST.0 && since >= LOST.1 {
            State::Lost
        } else if self.unfitting >= UNSURE.0 && since >= UNSURE.1 {
            State::Unsure
        } else if now.saturating_sub(heard_at) >= QUIET_MS {
            State::Waiting
        } else {
            State::Following
        }
    }

    /// Takes the unfinished text as it is, for good.
    fn finish(&mut self) {
        if self.open.is_some() {
            self.places = self.score(false);
        }
        self.done = self.open.take().map(|(u, _)| u).or(self.done);
        self.skip = 0;
    }

    /// The same, but more of that text may still come.
    fn settle(&mut self) {
        if let Some((_, words)) = &self.open {
            let n = words.len();
            self.places = self.score(false);
            self.skip = n;
        }
    }

    /// The places after the words of the unfinished text.
    fn score(&mut self, cut_short: bool) -> Places {
        let mut places = self.places.clone();
        let Some((_, words)) = &self.open else { return places };
        let new = words.get(self.skip.max(words.len().saturating_sub(LONGEST))..).unwrap_or_default();
        let (song, alike) = (&self.song, &mut self.alike);
        let mut before: Option<(Places, &String)> = None;
        for (i, word) in new.iter().enumerate() {
            let fits = fits(song, alike, word, cut_short && i + 1 == new.len());
            let mut next = step(song, &places, word, &fits);
            // One word of the song may be heard as two.
            if let Some((earlier, first)) = &before {
                let joined = format!("{first}{word}");
                let fits = fits_exactly(song, alike, &joined);
                join(song, &mut next, earlier, &fits);
            }
            before = Some((std::mem::replace(&mut places, next), word));
        }
        places
    }

    /// The slide to show when the singers are at `place`.
    fn slide_at(&self, place: usize, finished: bool) -> usize {
        let Some(word) = place.checked_sub(1).and_then(|i| self.song.words.get(i)) else { return self.shown };
        let next = self.song.after(word.slide);
        if let (Some(line), Some(next)) = (word.last_line, next) {
            let ahead = ((self.pace * AHEAD_S).round() as usize).clamp(1, 3).min(line / 2) + usize::from(finished);
            // Once the next slide is on, the rest of the line does not bring this one back.
            if word.left <= ahead || self.shown == next {
                return next;
            }
        }
        word.slide
    }

    fn decide(&mut self, places: &Places, new: u32, is_final: bool, same: bool, now: u64) -> Option<Move> {
        let best = if is_final { self.furthest(places) } else { places.best() };
        let trail = places.trail[best];
        let fits = trail.fit >= FITS && trail.weight >= 1.0;
        if fits {
            self.fitted_at = now;
            self.unfitting = 0;
        } else {
            self.unfitting = self.unfitting.saturating_add(new);
        }
        let to = self.slide_at(best, is_final);
        let sung = best.checked_sub(1).map(|i| self.song.words[i].slide);
        if self.operator.is_some() && fits && sung == Some(self.shown) {
            self.operator = None;
        }
        if to == self.shown || !fits {
            self.likely = None;
            return None;
        }
        let lead = self.lead(places, best, to, is_final);
        let kind = if self.song.after(self.shown) == Some(to) {
            Kind::Next
        } else if to > self.shown {
            Kind::Ahead
        } else {
            Kind::Back
        };
        let jump = Move { slide: to, kind, confidence: confidence(trail, lead, kind) };
        if let Some((at, from)) = self.operator {
            // Words from before the press are still coming in, and the operator may know better.
            if now < at + OPERATOR_MS || to == from || sung == Some(from) || trail.weight < JUMP_OPERATOR {
                return None;
            }
        }
        if kind == Kind::Next {
            // Leaving out most of the slide is a jump too, only a likelier one.
            if !trail.jumped || trail.weight >= 2.0 * JUMP {
                return (trail.weight >= GO_ON).then_some(jump);
            }
        }
        let soon = self.moved_at.is_some_and(|m| now < m + SOON_MS);
        let need = if soon { JUMP_SOON } else { JUMP };
        if trail.weight < need || trail.words < JUMP_WORDS || trail.fit < JUMP_FITS || lead < JUMP_LEAD {
            self.likely = None;
            return None;
        }
        // Unfinished text must say so twice.
        let twice = self.likely == Some(to) && !same;
        self.likely = Some(to);
        (is_final || twice).then_some(jump)
    }

    /// The best place once a phrase is finished. When its last words were misheard, "stopped short of
    /// the end of the slide" and "came to the end" are about as likely; singers finish their lines.
    fn furthest(&self, places: &Places) -> usize {
        let best = places.best();
        let Some(word) = best.checked_sub(1).and_then(|i| self.song.words.get(i)) else { return best };
        let end = best + word.left;
        let close = places.score[end] >= places.score[best] - NEAR_TIE && places.trail[end].fit >= FITS;
        if word.last_line.is_some() && close { end } else { best }
    }

    /// How much better the best place is than the best one that would show other words.
    fn lead(&self, places: &Places, best: usize, to: usize, finished: bool) -> f32 {
        let same = self.song.same[to];
        let other = (0..places.score.len()).filter(|&i| i > 0 && self.song.same[self.slide_at(i, finished)] != same).map(|i| places.score[i]).fold(FLOOR, f32::max);
        places.score[best] - other
    }
}

fn confidence(t: Trail, lead: f32, kind: Kind) -> f32 {
    let heard = (t.weight / 4.0).min(1.0);
    let clear = if kind == Kind::Next { 1.0 } else { (lead / 3.0).clamp(0.0, 1.0) };
    (0.5 * t.fit + 0.3 * heard + 0.2 * clear).clamp(0.0, 1.0)
}

/// How well a heard word fits each word of the vocabulary; 0 when it does not.
fn fits_exactly(song: &Song, seen: &mut HashMap<String, Vec<f32>>, word: &str) -> Vec<f32> {
    if let Some(f) = seen.get(word) {
        return f.clone();
    }
    let heard = Heard::new(word);
    let all: Vec<f32> = song.vocabulary.iter().map(|w| heard.like(w)).map(|l| if l >= ALIKE { l } else { 0.0 }).collect();
    if seen.len() > 4_000 {
        seen.clear();
    }
    seen.insert(word.to_owned(), all.clone());
    all
}

fn fits(song: &Song, seen: &mut HashMap<String, Vec<f32>>, word: &str, cut_short: bool) -> Vec<f32> {
    let mut all = fits_exactly(song, seen, word);
    if cut_short {
        let heard = Heard::new(word);
        for (f, w) in all.iter_mut().zip(&song.vocabulary) {
            if *f < 0.7 && heard.begins(w) {
                *f = 0.7;
            }
        }
    }
    all
}

/// Every place after one more word.
fn step(song: &Song, old: &Places, word: &str, fits: &[f32]) -> Places {
    let heard = weight(word);
    let extra = EXTRA * heard;
    let mut new = Places { score: old.score.iter().map(|s| s - extra).collect(), trail: old.trail.iter().map(|t| t.miss(heard)).collect(), taken: old.taken };
    let from = old.best();
    let here = from.checked_sub(1).and_then(|i| song.words.get(i)).map(|w| w.slide);
    for (i, w) in song.words.iter().enumerate() {
        let to = i + 1;
        let fit = fits[w.id];
        if fit == 0.0 {
            // One word heard as another: still a step forward, but it proves nothing.
            let s = old.score[i] - REPLACED;
            if s > new.score[to] {
                (new.score[to], new.trail[to]) = (s, old.trail[i].miss(heard));
            }
            continue;
        }
        let worth = fit * w.weight;
        for back in 0..=MISSED_AT_MOST.min(i) {
            let at = i - back;
            let s = old.score[at] - (song.missed[i] - song.missed[at]) + worth;
            if s > new.score[to] {
                (new.score[to], new.trail[to]) = (s, old.trail[at].hit(heard, worth));
            }
        }
        let s = old.score[from] - jump_cost(song, here, w) + worth;
        if s > new.score[to] {
            (new.score[to], new.trail[to]) = (s, Trail { fit: old.trail[from].fit, jumped: true, ..Trail::default() }.hit(heard, worth));
        }
    }
    let top = new.score.iter().copied().fold(f32::MIN, f32::max);
    for s in &mut new.score {
        *s = (*s - top).max(FLOOR);
    }
    new.taken += top;
    new
}

/// Two heard words taken together as one word of the song.
fn join(song: &Song, new: &mut Places, before: &Places, fits: &[f32]) {
    for (i, w) in song.words.iter().enumerate() {
        let fit = fits[w.id];
        if fit < 0.75 || w.weight < 1.0 {
            continue;
        }
        let s = before.score[i] + before.taken + fit - new.taken;
        if s > new.score[i + 1] {
            (new.score[i + 1], new.trail[i + 1]) = (s, before.trail[i].hit(1.0, fit));
        }
    }
}

/// What it costs to go on at `w` instead of the next word.
fn jump_cost(song: &Song, here: Option<usize>, w: &Word) -> f32 {
    let cost = match here {
        None => NEXT_PART,
        Some(h) if song.part[w.slide].0 == song.part[h].0 && w.slide <= h => REPEAT,
        Some(h) if song.after(h) == Some(w.slide) => NEXT_PART,
        Some(h) if w.slide < h => BACK,
        Some(_) => AHEAD,
    };
    let short_of_start = u8::from(!song.part[w.slide].1) + u8::from(!w.starts_slide) + u8::from(!w.starts_line);
    cost + NOT_AT_START * f32::from(short_of_start)
}
