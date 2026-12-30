//! The in-memory demo Bible (a few KJV chapters, public domain) and the `--demo` desk contents.
//! Replaced by `rhema-bible::VerseStore` and live services as they land.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use rhema_core::{Action, Input, OperatorVia, Passage, PassageRef, TranslationCode, VerseLookup};
use rhema_ui::feeds::{Listen, Mark, Section, TranscriptLine};
use rhema_ui::{AppState, BibleView, dispatch, queue_passage};

/// KJV (1769, public domain): Genesis 1, Psalm 23, Isaiah 40, John 3, Romans 8, Ephesians 2,
/// Hebrews 11 and 1 John 4. One verse per line: book, chapter, verse, text, tab-separated.
const SAMPLE: &str = include_str!("../data/kjv-sample.tsv");

fn sample_verses() -> impl Iterator<Item = (u8, u16, u16, &'static str)> {
    SAMPLE.lines().filter_map(|line| {
        let mut f = line.splitn(4, '\t');
        Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?))
    })
}

pub struct DemoBible {
    code: TranslationCode,
    verses: HashMap<(u8, u16, u16), Arc<str>>,
    max: BTreeMap<(u8, u16), u16>,
}

impl DemoBible {
    pub fn kjv() -> Self {
        let mut verses = HashMap::new();
        let mut max = BTreeMap::new();
        for (b, c, v, t) in sample_verses() {
            verses.insert((b, c, v), Arc::from(t));
            let m = max.entry((b, c)).or_insert(0);
            *m = (*m).max(v);
        }
        Self {
            code: kjv_code(),
            verses,
            max,
        }
    }
}

pub fn kjv_code() -> TranslationCode {
    TranslationCode::new("KJV").expect("valid code")
}

impl VerseLookup for DemoBible {
    fn text(&self, code: &TranslationCode, r: PassageRef) -> Option<Arc<str>> {
        (*code == self.code)
            .then(|| self.verses.get(&(r.book, r.chapter, r.verse)).cloned())
            .flatten()
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.max.get(&(book, chapter)).copied()
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        *code == self.code
    }
}

impl BibleView for DemoBible {
    fn translations(&self) -> Vec<TranslationCode> {
        vec![self.code.clone()]
    }
    fn keyword_search(&self, code: &TranslationCode, query: &str, limit: usize) -> Vec<PassageRef> {
        if *code != self.code {
            return Vec::new();
        }
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<PassageRef> = self
            .verses
            .iter()
            .filter(|(_, t)| {
                let t = t.to_lowercase();
                words.iter().all(|w| t.contains(w.as_str()))
            })
            .filter_map(|(&(b, c, v), _)| PassageRef::new(b, c, v))
            .collect();
        hits.sort();
        hits.truncate(limit);
        hits
    }
}

fn verse(book: u8, chapter: u16, v: u16) -> Passage {
    Passage::verse(PassageRef::new(book, chapter, v).expect("canonical"))
}

/// Seconds into the demo service (the listening bar reads 32:14).
pub const DEMO_CLOCK: f64 = 32.0 * 60.0 + 14.0;

/// Fills the desk as the approved mockup shows it: a running transcript, three direct references
/// and three paraphrases, four queued verses, Genesis 1:9 on air and 1:10 staged.
pub fn seed(s: &mut AppState) {
    let ui = OperatorVia::Ui;
    s.ui.clock_offset = DEMO_CLOCK;
    s.feeds.now = DEMO_CLOCK;
    s.feeds.latency_ms = Some(180);
    s.feeds.listen = Listen::Listening { since: 0.0 };
    s.feeds.level = [0.35, 0.65, 0.95, 0.55, 0.0, 0.0];

    let line = |text: &str, marks: &[(&str, Passage)]| TranscriptLine {
        text: text.to_owned(),
        marks: marks
            .iter()
            .filter_map(|(phrase, p)| {
                text.find(phrase).map(|i| Mark {
                    start: i,
                    end: i + phrase.len(),
                    passage: *p,
                })
            })
            .collect(),
    };
    s.feeds.transcript = vec![
        line(
            "So church, before we go any further, I want you to understand what love really costs.",
            &[],
        ),
        line(
            "And that is why John three sixteen matters so much to us. For God so loved the world. Not some of the world. The whole world.",
            &[("John three sixteen", verse(43, 3, 16))],
        ),
        line(
            "Say it with me: the Lord is my shepherd, I shall not want.",
            &[(
                "the Lord is my shepherd, I shall not want",
                verse(19, 23, 1),
            )],
        ),
    ];
    s.feeds.partial = Some(line(
        "Now turn with me to Genesis one verse nine",
        &[("Genesis one verse nine", verse(1, 1, 9))],
    ));

    // Oldest first, so the newest lands on top.
    let at = |s: &mut AppState, secs_ago: f64| s.feeds.now = DEMO_CLOCK - secs_ago;
    at(s, 180.0);
    s.feeds
        .push(Section::Paraphrase, verse(62, 4, 9), Some(0.64), None);
    at(s, 120.0);
    s.feeds
        .push(Section::Paraphrase, verse(45, 8, 28), Some(0.81), None);
    at(s, 40.0);
    s.feeds.push(
        Section::Paraphrase,
        verse(19, 23, 1),
        Some(0.86),
        Some("the Lord is my shepherd, I shall not want".into()),
    );
    at(s, 360.0);
    s.feeds
        .push(Section::Direct, verse(49, 2, 8), Some(0.92), None);
    at(s, 120.0);
    s.feeds
        .push(Section::Direct, verse(43, 3, 16), Some(0.97), None);
    at(s, 2.0);
    s.feeds
        .push(Section::Direct, verse(1, 1, 9), Some(0.96), None);

    for (secs_ago, p, source) in [
        (120.0, verse(45, 8, 28), "Paraphrase"),
        (240.0, verse(19, 23, 1), "Paraphrase"),
        (540.0, verse(58, 11, 1), "Added by you"),
        (720.0, verse(23, 40, 31), "Direct"),
    ] {
        at(s, secs_ago);
        queue_passage(s, p, source);
    }
    s.feeds.now = DEMO_CLOCK;

    // The output service would report a visible display; the stub sink has none, so confirm.
    rhema_ui::apply(s, Input::OutputsAvailable(true));
    dispatch(s, Action::PresentPassage(verse(1, 1, 9)), ui);
    dispatch(s, Action::LiveSet(true), ui);
    dispatch(s, Action::PreviewSet(verse(1, 1, 10)), ui);
    s.ui.reveal = Some(rhema_ui::Reveal::if_hidden(rhema_ui::verse_key(
        PassageRef::new(1, 1, 9).expect("canonical"),
    )));
    s.ui.toast = None;
}
