//! The in-memory demo Bible (a few KJV chapters, public domain) and the `--demo` desk contents.
//! Replaced by `rhema-bible::VerseStore` and live services as they land.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use rhema_core::{
    Action, CardIn, Input, Millis, OperatorVia, Passage, PassageRef, QueueOrigin, RunId, Score, Segment,
    TranslationCode, VerseLookup,
};
use rhema_ui::listening::{Bar, Mark, Mic, Note};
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

/// Milliseconds into the demo service (the listening bar reads 32:14).
pub const DEMO_CLOCK: Millis = Millis((32 * 60 + 14) * 1000);

/// One thing that happened during the demo service.
enum Event {
    Direct(Passage, u16),
    Paraphrase(Passage, Option<&'static str>),
    Queued(Passage, QueueOrigin),
}

/// The demo desk with a silent microphone and a lost connection.
pub fn trouble(s: &mut AppState) {
    seed(s);
    s.listening.mic = Mic::Silent;
    s.listening.notes = BTreeMap::from([
        (Note::Connection, "No connection to Deepgram. Trying again every 10 seconds.".to_owned()),
        (
            Note::Mic,
            "Rhema is getting silence from Pulpit mic. Check that it is on and that Rhema may use the microphone.".to_owned(),
        ),
    ]);
    s.listening.meter.set(0.0);
}

/// An empty desk that cannot listen yet.
pub fn blocked(s: &mut AppState) {
    rhema_ui::apply(s, Input::ListenBlocked(Some("Add a Deepgram key to start listening.".into())));
}

/// Fills the desk as the approved mockup shows it: a running transcript, three direct references
/// and three paraphrases, four queued verses, Genesis 1:9 on air and 1:10 staged. Everything goes
/// in through `Core`'s inputs, in the order it happened.
pub fn seed(s: &mut AppState) {
    use Event::*;
    use rhema_ui::apply;
    let ui = OperatorVia::Ui;
    let session = s.core.session;
    s.ui.clock_offset = DEMO_CLOCK;
    s.listening.latency_ms = Some(180);
    s.listening.bar = Bar::Listening { since: Millis(0) };
    s.listening.meter.set(0.62);
    // The longest retention Settings allows, so the older demo paraphrases are still listed.
    s.core.feeds.limits.retain_ms = 300_000;

    let run = RunId(1);
    apply(s, Input::RunStarted(run));

    let psalm = verse(19, 23, 1);
    for (secs_ago, event) in [
        (720, Queued(verse(45, 8, 28), QueueOrigin::Paraphrase)),
        (540, Queued(psalm, QueueOrigin::Paraphrase)),
        (360, Direct(verse(49, 2, 8), 920)),
        (240, Queued(verse(58, 11, 1), QueueOrigin::Manual)),
        (180, Paraphrase(verse(62, 4, 9), Some("God showed us His love when He sent His Son"))),
        (120, Queued(verse(23, 40, 31), QueueOrigin::Direct)),
        (120, Paraphrase(verse(45, 8, 28), Some("everything is working together for your good"))),
        (120, Direct(verse(43, 3, 16), 970)),
        (40, Paraphrase(psalm, Some("the Lord is my shepherd, I shall not want"))),
        (2, Direct(verse(1, 1, 9), 960)),
    ] {
        s.now = Millis(DEMO_CLOCK.0 - secs_ago * 1000);
        let card = |passage, score, heard: Option<&str>| CardIn {
            passage,
            score,
            heard: heard.map(Arc::from),
            reason: None,
        };
        match event {
            Direct(p, score) => {
                apply(s, Input::DirectCard { card: card(p, Score::Confidence(score), None), session });
            }
            Paraphrase(p, heard) => {
                apply(s, Input::Paraphrases { batch: vec![card(p, Score::Keyword, heard)], session });
            }
            Queued(p, origin) => queue_passage(s, p, origin),
        }
    }
    s.now = DEMO_CLOCK;

    let lines: [(&str, Option<(&str, Passage)>); 4] = [
        ("So church, before we go any further, I want you to understand what love really costs.", None),
        (
            "And that is why John three sixteen matters so much to us. For God so loved the world. Not some of the world. The whole world.",
            Some(("John three sixteen", verse(43, 3, 16))),
        ),
        (
            "Say it with me: the Lord is my shepherd, I shall not want.",
            Some(("the Lord is my shepherd, I shall not want", psalm)),
        ),
        ("Now turn with me to Genesis one verse nine", Some(("Genesis one verse nine", verse(1, 1, 9)))),
    ];
    let last = lines.len() - 1;
    for (i, (text, mark)) in lines.into_iter().enumerate() {
        let utterance = i as u64 + 1;
        if let Some((phrase, passage)) = mark
            && let Some(start) = text.find(phrase)
        {
            let end = start + phrase.len();
            s.listening.marks.insert(utterance, vec![Mark { start, end, passage }]);
        }
        let segment = Segment { utterance, text: text.into(), start_ms: 0, end_ms: 0, replayed: false };
        apply(s, Input::Transcript { segment, is_final: i != last, session, run });
    }

    // The output service would report a visible display; the stub sink has none.
    apply(s, Input::OutputsAvailable(true));
    dispatch(s, Action::PresentPassage(verse(1, 1, 9)), ui);
    dispatch(s, Action::LiveSet(true), ui);
    dispatch(s, Action::PreviewSet(verse(1, 1, 10)), ui);
    s.ui.reveal = Some(rhema_ui::Reveal::if_hidden(rhema_ui::verse_key(
        PassageRef::new(1, 1, 9).expect("canonical"),
    )));
    crate::services::themes::demo::seed(s);
    s.ui.toast = None;
}
