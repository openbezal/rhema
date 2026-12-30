//! The regression corpus (§5): the replay format (`meta.json`, `events.jsonl`, `expect.jsonl`),
//! a [`Session`] that drives the real actor plus the real `rhema-core` reducer on a replay clock,
//! expectation checking and the §5.4 metrics.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use rhema_core::canon;
use rhema_core::{
    Action, Core, Input as CoreInput, OperatorVia, Passage, PassageRef, SessionRev, Source,
    TranslationCode,
};
use serde::{Deserialize, Serialize};

use crate::clock::{Clock, ManualClock, Millis};
use crate::detector::{DetectionEvent, Detector, Emitted, Input, RunId, Settings, Transcript};
use crate::paraphrase::Reason;
use crate::reading::ReadingEvent;
use crate::testing::{FixtureBible, FixtureSearch};

pub const FORMAT: &str = "rhema-replay/1";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MetaSettings {
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub follow: bool,
    #[serde(default = "yes")]
    pub follow_reading: bool,
    #[serde(default)]
    pub embeddings: bool,
    #[serde(default)]
    pub voice_translation: bool,
}

fn yes() -> bool {
    true
}

/// `meta.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub format: String,
    pub name: String,
    #[serde(default = "en")]
    pub language: String,
    pub primary_translation: String,
    #[serde(default)]
    pub installed: Vec<String>,
    #[serde(default)]
    pub settings: MetaSettings,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub duration_ms: u64,
}

fn en() -> String {
    "en".to_owned()
}

/// One `events.jsonl` line; `t_ms` is monotonic from session start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Partial {
        t_ms: u64,
        utt: u64,
        #[serde(default)]
        seq: u32,
        text: String,
    },
    Final {
        t_ms: u64,
        utt: u64,
        text: String,
    },
    Operator {
        t_ms: u64,
        action: String,
        #[serde(default, rename = "ref")]
        reference: Option<String>,
        #[serde(default)]
        translation: Option<String>,
        #[serde(default)]
        value: Option<bool>,
    },
}

impl Event {
    pub fn t_ms(&self) -> u64 {
        match self {
            Event::Partial { t_ms, .. }
            | Event::Final { t_ms, .. }
            | Event::Operator { t_ms, .. } => *t_ms,
        }
    }
}

/// A reference pattern in `must_not`: a full reference or `{ "book": "OBA", "chapter": 1 }`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pattern {
    Ref(String),
    Book {
        book: String,
        #[serde(default)]
        chapter: Option<u16>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Max {
    pub max: usize,
}

/// One `expect.jsonl` line. Exactly one selector (`after`, `by_ms`, `at_end`, `window_ms`) plus
/// any checks. Unknown keys are an error: a misspelt check would otherwise check nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// "utt:N": events produced while processing utterance N (its partials and final).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Events produced up to this time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_end: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_ms: Option<[u64; 2]>,
    /// "direct" (default) or "paraphrase".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must_not: Vec<Pattern>,
    /// The list is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// Top paraphrase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    /// Reason of the top paraphrase: exact_verse, phrase, key_terms, passage_being_read, introduced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Reading position (after the utterance, or at the end).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// Live passage (after the utterance, or at the end); "clear" for nothing on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_changes: Option<Max>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withdrawn: Vec<String>,
    /// Reading advances expected (in order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advances: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged: Option<String>,
    /// Expected translation switch code; "" for no switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_max: Option<usize>,
    /// Largest reading buffer seen during the replay, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_max: Option<usize>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("{path}:{line}: {source}")]
    Json {
        path: String,
        line: usize,
        source: serde_json::Error,
    },
    #[error("{0}")]
    Invalid(String),
}

/// A loaded replay case.
#[derive(Clone, Debug)]
pub struct Case {
    pub meta: Meta,
    pub events: Vec<Event>,
    pub expect: Vec<Expect>,
}

fn read(path: &Path) -> Result<String, ReplayError> {
    std::fs::read_to_string(path).map_err(|source| ReplayError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, ReplayError> {
    let text = read(path)?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        out.push(
            serde_json::from_str(line).map_err(|source| ReplayError::Json {
                path: path.display().to_string(),
                line: i + 1,
                source,
            })?,
        );
    }
    Ok(out)
}

impl Case {
    pub fn load(dir: &Path) -> Result<Self, ReplayError> {
        let meta_path = dir.join("meta.json");
        let meta: Meta =
            serde_json::from_str(&read(&meta_path)?).map_err(|source| ReplayError::Json {
                path: meta_path.display().to_string(),
                line: 0,
                source,
            })?;
        if meta.format != FORMAT {
            return Err(ReplayError::Invalid(format!(
                "{}: unknown format {:?}",
                dir.display(),
                meta.format
            )));
        }
        let events = jsonl(&dir.join("events.jsonl"))?;
        let expect_path = dir.join("expect.jsonl");
        let expect = if expect_path.exists() {
            jsonl(&expect_path)?
        } else {
            Vec::new()
        };
        let case = Self {
            meta,
            events,
            expect,
        };
        case.validate()?;
        Ok(case)
    }

    /// Translation codes are valid and every operator event is one the runner acts on.
    pub fn validate(&self) -> Result<(), ReplayError> {
        let bad = |msg: String| ReplayError::Invalid(format!("{}: {msg}", self.meta.name));
        for code in std::iter::once(&self.meta.primary_translation).chain(&self.meta.installed) {
            if TranslationCode::new(code).is_err() {
                return Err(bad(format!("invalid translation code {code:?}")));
            }
        }
        for e in &self.events {
            let Event::Operator {
                t_ms,
                action,
                reference,
                ..
            } = e
            else {
                continue;
            };
            match action.as_str() {
                "present" => {
                    if reference.as_deref().and_then(parse_ref).is_none() {
                        return Err(bad(format!(
                            "operator present at {t_ms} ms has no valid ref ({reference:?})"
                        )));
                    }
                }
                "clear" | "new_session" | "auto" | "follow" => {}
                other => {
                    return Err(bad(format!(
                        "unknown operator action {other:?} at {t_ms} ms"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Parse "JHN 3:16", "ROM 8:28-30" (USFM book code, `C:V[-E]`).
pub fn parse_ref(s: &str) -> Option<Passage> {
    let (code, rest) = s.trim().split_once(' ')?;
    let book = canon::book_by_usfm(code)?.number;
    let (c, v) = rest.split_once(':')?;
    let chapter: u16 = c.parse().ok()?;
    let (start, end) = match v.split_once(['-', '–']) {
        Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
        None => {
            let a: u16 = v.parse().ok()?;
            (a, a)
        }
    };
    let first = PassageRef::new(book, chapter, start)?;
    Passage::range(first, end)
}

/// Format a passage as a USFM reference.
pub fn fmt_ref(p: &Passage) -> String {
    let code = canon::book(p.book).map_or("???", |b| b.usfm);
    if p.start == p.end {
        format!("{code} {}:{}", p.chapter, p.start)
    } else {
        format!("{code} {}:{}-{}", p.chapter, p.start, p.end)
    }
}

fn fmt_pos(r: &PassageRef) -> String {
    fmt_ref(&Passage::verse(*r))
}

/// One logged event with the time and utterance it was produced at.
#[derive(Clone, Debug)]
pub struct Logged {
    pub t_ms: Millis,
    pub emitted: Emitted,
}

/// After each utterance's final: reading position and Live.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub utt: u64,
    pub reading: Option<PassageRef>,
    pub live: Option<Passage>,
}

/// The real actor + the real reducer on a replay clock, with fixture Bible and search.
pub struct Session {
    pub clock: ManualClock,
    pub detector: Detector,
    pub core: Core,
    pub bible: Arc<FixtureBible>,
    pub search: FixtureSearch,
    pub log: Vec<Logged>,
    pub snapshots: Vec<Snapshot>,
    /// (time, new Live passage) for every Live change.
    pub live_changes: Vec<(Millis, Option<Passage>)>,
    pub buffer_max: usize,
    /// Per-input detection compute time, µs (partials only).
    pub partial_us: Vec<u64>,
    pub panics: usize,
    utt: u64,
    session: SessionRev,
}

impl Session {
    pub fn new(primary: &str, installed: &[&str], settings: impl FnOnce(&mut Settings)) -> Self {
        let bible = Arc::new(FixtureBible::with_installed(installed));
        let clock = ManualClock::new();
        let code = TranslationCode::new(primary).expect("valid primary code");
        let mut s = Settings::new(code.clone());
        settings(&mut s);
        let detector = Detector::new(bible.clone(), Arc::new(clock.clone()), s);
        let mut core = Core::new(code);
        core.apply(CoreInput::OutputsAvailable(true), &*bible);
        let search = FixtureSearch::new(&bible);
        Self {
            clock,
            detector,
            core,
            bible,
            search,
            log: Vec::new(),
            snapshots: Vec::new(),
            live_changes: Vec::new(),
            buffer_max: 0,
            partial_us: Vec::new(),
            panics: 0,
            utt: 0,
            session: SessionRev(0),
        }
    }

    /// KJV primary; KJV, NIV, NKJV installed; Follow the reading on; everything else default.
    pub fn kjv() -> Self {
        Self::new("KJV", &["KJV", "NIV", "NKJV"], |_| {})
    }

    pub fn set_auto(&mut self, on: bool) {
        self.core.apply(
            CoreInput::Action {
                action: Action::AutoSet(on),
                source: Source::Operator(OperatorVia::Ui),
            },
            &*self.bible,
        );
    }
    pub fn set_follow(&mut self, on: bool) {
        self.core.apply(
            CoreInput::Action {
                action: Action::FollowSet(on),
                source: Source::Operator(OperatorVia::Ui),
            },
            &*self.bible,
        );
    }

    fn live(&self) -> Option<Passage> {
        self.core.live_passage()
    }

    fn apply_core(&mut self, input: CoreInput) {
        let before = self.live();
        self.core.apply(input, &*self.bible);
        let after = self.live();
        if before != after {
            self.live_changes.push((self.clock.now_ms(), after));
        }
    }

    fn feed(&mut self, input: Input, measure: bool) -> Vec<Emitted> {
        let start = Instant::now();
        let det = &mut self.detector;
        let search = &self.search;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            det.handle_inline(input, Some(search))
        }));
        let events = match result {
            Ok(e) => e,
            Err(_) => {
                self.panics += 1;
                Vec::new()
            }
        };
        if measure {
            self.partial_us
                .push(u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX));
        }
        let now = self.clock.now_ms();
        for e in &events {
            if let Some(input) = e.core_input(self.core.live.rev) {
                self.apply_core(input);
            }
            self.log.push(Logged {
                t_ms: now,
                emitted: e.clone(),
            });
        }
        self.buffer_max = self.buffer_max.max(self.detector.reading_buffer_bytes());
        events
    }

    fn transcript(&mut self, utt: u64, text: &str, is_final: bool) -> Vec<Emitted> {
        let t = Transcript {
            session: self.session,
            run: RunId(0),
            utterance: utt,
            seq: 0,
            text: text.to_owned(),
            is_final,
        };
        let out = self.feed(Input::Transcript(t), !is_final);
        if is_final {
            self.snapshots.push(Snapshot {
                utt,
                reading: self.detector.reading_position(),
                live: self.live(),
            });
        }
        out
    }

    /// Move the replay clock.
    pub fn at(&mut self, ms: Millis) -> &mut Self {
        self.clock.set(ms);
        self
    }

    /// A partial of the current utterance.
    pub fn partial(&mut self, text: &str) -> Vec<Emitted> {
        let utt = self.utt + 1;
        self.transcript(utt, text, false)
    }

    /// The final of the current utterance; the next text starts a new utterance.
    pub fn say(&mut self, text: &str) -> Vec<Emitted> {
        self.utt += 1;
        let utt = self.utt;
        self.transcript(utt, text, true)
    }

    /// Re-deliver the final of an earlier utterance.
    pub fn redeliver(&mut self, utt: u64, text: &str) -> Vec<Emitted> {
        self.transcript(utt, text, true)
    }

    /// Operator presents a passage (seeds reading mode, DET-80 b).
    pub fn operator_present(&mut self, p: Passage) {
        self.apply_core(CoreInput::Action {
            action: Action::PresentPassage(p),
            source: Source::Operator(OperatorVia::Ui),
        });
        let session = self.session;
        self.feed(
            Input::OperatorPresent {
                session,
                passage: p,
            },
            false,
        );
    }

    pub fn new_session(&mut self) {
        self.session = SessionRev(self.session.0 + 1);
        self.core.session = self.session;
        let session = self.session;
        self.feed(Input::Reset { session }, false);
    }

    /// Run one replay event.
    pub fn event(&mut self, e: &Event) {
        self.clock.set(e.t_ms());
        match e {
            Event::Partial { utt, text, .. } => {
                self.utt = self.utt.max(utt.saturating_sub(1));
                self.transcript(*utt, text, false);
            }
            Event::Final { utt, text, .. } => {
                self.utt = self.utt.max(*utt);
                self.transcript(*utt, text, true);
            }
            Event::Operator {
                action,
                reference,
                value,
                ..
            } => match action.as_str() {
                "present" => {
                    if let Some(p) = reference.as_deref().and_then(parse_ref) {
                        self.operator_present(p);
                    }
                }
                "clear" => self.apply_core(CoreInput::Action {
                    action: Action::Clear,
                    source: Source::Operator(OperatorVia::Ui),
                }),
                "new_session" => self.new_session(),
                "auto" => self.set_auto(value.unwrap_or(true)),
                "follow" => self.set_follow(value.unwrap_or(true)),
                _ => {}
            },
        }
    }
}

/// Helpers over emitted events.
pub fn direct(events: &[Emitted]) -> Vec<Passage> {
    events
        .iter()
        .filter_map(|e| {
            if let DetectionEvent::Direct(c) = &e.event {
                Some(c.passage)
            } else {
                None
            }
        })
        .collect()
}
pub fn paraphrases(events: &[Emitted]) -> Vec<(PassageRef, Reason)> {
    events
        .iter()
        .filter_map(|e| {
            if let DetectionEvent::Paraphrase(c) = &e.event {
                Some((c.verse, c.reason))
            } else {
                None
            }
        })
        .collect()
}
pub fn advances(events: &[Emitted]) -> Vec<Passage> {
    events
        .iter()
        .filter_map(|e| {
            if let DetectionEvent::Reading(ReadingEvent::Advance { passage, .. }) = &e.event {
                Some(*passage)
            } else {
                None
            }
        })
        .collect()
}

fn reason_name(r: Reason) -> &'static str {
    match r {
        Reason::ExactVerse => "exact_verse",
        Reason::Phrase { .. } => "phrase",
        Reason::KeyTerms { .. } => "key_terms",
        Reason::PassageBeingRead => "passage_being_read",
        Reason::Introduced => "introduced",
    }
}

fn pattern_matches(p: &Pattern, x: &Passage) -> bool {
    match p {
        Pattern::Ref(s) => parse_ref(s).is_some_and(|r| r == *x),
        Pattern::Book { book, chapter } => {
            canon::book_by_usfm(book).is_some_and(|b| b.number == x.book)
                && chapter.is_none_or(|c| c == x.chapter)
        }
    }
}

/// Metrics for one replay (§5.4).
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub direct_emitted: usize,
    pub direct_labelled: usize,
    pub direct_true: usize,
    pub direct_found: usize,
    pub false_auto_presents: usize,
    pub compute_us: [u64; 3],
    pub reading_expected: usize,
    pub reading_right: usize,
    pub paraphrase_queries: usize,
    pub paraphrase_r1: usize,
    pub paraphrase_r5: usize,
    pub paraphrase_rr: f64,
    pub switches_expected: usize,
    pub switches_right: usize,
    pub spurious_switches: usize,
    pub peak_buffer_bytes: usize,
    pub end_history: usize,
    pub panics: usize,
}

fn ratio(a: usize, b: usize) -> String {
    if b == 0 {
        "n/a".to_owned()
    } else {
        format!("{:.3}", a as f64 / b as f64)
    }
}

impl fmt::Display for Metrics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "  direct precision      {} ({}/{})",
            ratio(self.direct_true, self.direct_emitted),
            self.direct_true,
            self.direct_emitted
        )?;
        writeln!(
            f,
            "  direct recall         {} ({}/{})",
            ratio(self.direct_found, self.direct_labelled),
            self.direct_found,
            self.direct_labelled
        )?;
        writeln!(f, "  false Auto presents   {}", self.false_auto_presents)?;
        writeln!(
            f,
            "  detect compute µs     p50 {} · p95 {} · p99 {} (per partial, replay clock)",
            self.compute_us[0], self.compute_us[1], self.compute_us[2]
        )?;
        writeln!(
            f,
            "  reading follow acc.   {} ({}/{})",
            ratio(self.reading_right, self.reading_expected),
            self.reading_right,
            self.reading_expected
        )?;
        let rr = if self.paraphrase_queries == 0 {
            "n/a".to_owned()
        } else {
            format!("{:.3}", self.paraphrase_rr / self.paraphrase_queries as f64)
        };
        writeln!(
            f,
            "  paraphrase R@1/R@5    {} / {} · MRR@10 {} (n={})",
            ratio(self.paraphrase_r1, self.paraphrase_queries),
            ratio(self.paraphrase_r5, self.paraphrase_queries),
            rr,
            self.paraphrase_queries
        )?;
        writeln!(
            f,
            "  voice commands        {} ({}/{})",
            ratio(self.switches_right, self.switches_expected),
            self.switches_right,
            self.switches_expected
        )?;
        writeln!(f, "  spurious switches     {}", self.spurious_switches)?;
        writeln!(
            f,
            "  actor buffers         peak reading {} B · history {} (RSS not measured in-process)",
            self.peak_buffer_bytes, self.end_history
        )?;
        write!(f, "  panics                {}", self.panics)
    }
}

/// The result of running one case.
#[derive(Debug)]
pub struct Report {
    pub name: String,
    pub failures: Vec<String>,
    pub checks: usize,
    pub metrics: Metrics,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// Run a case and check its expectations. A case that is not valid fails; it never panics and
/// its bad events are never skipped.
pub fn run_case(case: &Case) -> Report {
    if let Err(e) = case.validate() {
        return Report {
            name: case.meta.name.clone(),
            failures: vec![e.to_string()],
            checks: 0,
            metrics: Metrics::default(),
        };
    }
    let installed: Vec<&str> = if case.meta.installed.is_empty() {
        vec![case.meta.primary_translation.as_str()]
    } else {
        case.meta.installed.iter().map(String::as_str).collect()
    };
    let ms = case.meta.settings.clone();
    let mut s = Session::new(&case.meta.primary_translation, &installed, |st| {
        st.follow_reading = ms.follow_reading;
        st.voice_translation = ms.voice_translation;
    });
    s.set_auto(ms.auto);
    s.set_follow(ms.follow);
    for e in &case.events {
        s.event(e);
    }
    check(case, &s)
}

fn check(case: &Case, s: &Session) -> Report {
    let mut failures = Vec::new();
    let mut m = Metrics::default();
    let mut checks = 0;
    let utt_of = |sel: &str| sel.strip_prefix("utt:").and_then(|n| n.parse::<u64>().ok());
    let mut labelled: Vec<Passage> = Vec::new();
    for (i, x) in case.expect.iter().enumerate() {
        let line = i + 1;
        let mut fail = |msg: String| failures.push(format!("expect line {line}: {msg}"));
        let selected: Vec<Emitted> = if let Some(sel) = &x.after {
            match utt_of(sel) {
                Some(u) => s
                    .log
                    .iter()
                    .filter(|l| l.emitted.utterance == Some(u))
                    .map(|l| l.emitted.clone())
                    .collect(),
                None => {
                    fail(format!("bad selector {sel:?}"));
                    continue;
                }
            }
        } else if let Some(by) = x.by_ms {
            s.log
                .iter()
                .filter(|l| l.t_ms <= by)
                .map(|l| l.emitted.clone())
                .collect()
        } else if let Some([a, b]) = x.window_ms {
            s.log
                .iter()
                .filter(|l| l.t_ms >= a && l.t_ms <= b)
                .map(|l| l.emitted.clone())
                .collect()
        } else {
            s.log.iter().map(|l| l.emitted.clone()).collect()
        };
        let paraphrase = x.list.as_deref() == Some("paraphrase");
        let cards = direct(&selected);
        let paras = paraphrases(&selected);
        for r in &x.must {
            checks += 1;
            let Some(p) = parse_ref(r) else {
                fail(format!("bad reference {r:?}"));
                continue;
            };
            if paraphrase {
                m.paraphrase_queries += 1;
                match paras.iter().position(|(v, _)| *v == p.first()) {
                    Some(k) => {
                        m.paraphrase_r1 += usize::from(k == 0);
                        m.paraphrase_r5 += usize::from(k < 5);
                        if k < 10 {
                            m.paraphrase_rr += 1.0 / (k + 1) as f64;
                        }
                    }
                    None => fail(format!(
                        "paraphrase {r} missing; got {:?}",
                        paras.iter().map(|(v, _)| fmt_pos(v)).collect::<Vec<_>>()
                    )),
                }
            } else {
                labelled.push(p);
                if !cards.contains(&p) {
                    fail(format!(
                        "direct {r} missing; got {:?}",
                        cards.iter().map(fmt_ref).collect::<Vec<_>>()
                    ));
                }
            }
        }
        for pat in &x.must_not {
            checks += 1;
            // A pattern that names no book or reference can never match: fail, do not pass.
            let valid = match pat {
                Pattern::Ref(r) => parse_ref(r).is_some(),
                Pattern::Book { book, .. } => canon::book_by_usfm(book).is_some(),
            };
            if !valid {
                fail(format!("bad must_not pattern {pat:?}"));
                continue;
            }
            if let Some(bad) = cards.iter().find(|c| pattern_matches(pat, c)) {
                fail(format!("unexpected direct {}", fmt_ref(bad)));
            }
        }
        if x.none == Some(true) {
            checks += 1;
            if paraphrase && !paras.is_empty() {
                fail(format!(
                    "expected no paraphrases, got {:?}",
                    paras.iter().map(|(v, _)| fmt_pos(v)).collect::<Vec<_>>()
                ));
            }
            if !paraphrase && !cards.is_empty() {
                fail(format!(
                    "expected no direct cards, got {:?}",
                    cards.iter().map(fmt_ref).collect::<Vec<_>>()
                ));
            }
        }
        if let Some(n) = x.count {
            checks += 1;
            let got = if paraphrase { paras.len() } else { cards.len() };
            if got != n {
                fail(format!("expected {n} cards, got {got}"));
            }
        }
        if let Some(first) = &x.first {
            checks += 1;
            m.paraphrase_queries += 1;
            let want = parse_ref(first).map(|p| p.first());
            match paras.iter().position(|(v, _)| Some(*v) == want) {
                Some(k) => {
                    m.paraphrase_r1 += usize::from(k == 0);
                    m.paraphrase_r5 += usize::from(k < 5);
                    if k < 10 {
                        m.paraphrase_rr += 1.0 / (k + 1) as f64;
                    }
                    if k != 0 {
                        fail(format!(
                            "top paraphrase is {:?}, wanted {first}",
                            paras.first().map(|(v, _)| fmt_pos(v))
                        ));
                    }
                }
                None => fail(format!("paraphrase {first} missing")),
            }
        }
        if let Some(reason) = &x.reason {
            checks += 1;
            if paras.first().map(|(_, r)| reason_name(*r)) != Some(reason.as_str()) {
                fail(format!(
                    "top paraphrase reason {:?}, wanted {reason}",
                    paras.first().map(|(_, r)| reason_name(*r))
                ));
            }
        }
        let snapshot = x
            .after
            .as_deref()
            .and_then(utt_of)
            .and_then(|u| s.snapshots.iter().rev().find(|sn| sn.utt == u));
        if let Some(want) = &x.reading {
            checks += 1;
            m.reading_expected += 1;
            let got = match (&x.after, snapshot) {
                (Some(_), Some(sn)) => sn.reading,
                _ => s.detector.reading_position(),
            };
            if got.map(|g| fmt_pos(&g)).as_deref() == Some(want.as_str()) {
                m.reading_right += 1;
            } else {
                fail(format!(
                    "reading at {:?}, wanted {want}",
                    got.map(|g| fmt_pos(&g))
                ));
            }
        }
        if let Some(want) = &x.live {
            checks += 1;
            let got = match (&x.after, snapshot) {
                (Some(_), Some(sn)) => sn.live,
                _ => s.core.live_passage(),
            };
            let got_s = got.map_or("clear".to_owned(), |p| fmt_ref(&p));
            if got_s != *want {
                fail(format!("Live is {got_s}, wanted {want}"));
            }
        }
        if let Some(max) = x.live_changes {
            // With no window, the whole replay.
            let [a, b] = x.window_ms.unwrap_or([0, u64::MAX]);
            checks += 1;
            let n = s
                .live_changes
                .iter()
                .filter(|(t, _)| *t >= a && *t <= b)
                .count();
            if n > max.max {
                fail(format!("{n} Live changes in [{a}, {b}], max {}", max.max));
            }
        }
        for w in &x.withdrawn {
            checks += 1;
            let p = parse_ref(w);
            if !selected.iter().any(
                |e| matches!(e.event, DetectionEvent::Withdrawn { passage } if Some(passage) == p),
            ) {
                fail(format!("{w} not withdrawn"));
            }
        }
        if !x.advances.is_empty() {
            checks += 1;
            let got: Vec<String> = advances(&selected).iter().map(fmt_ref).collect();
            if got != x.advances {
                fail(format!("advances {got:?}, wanted {:?}", x.advances));
            }
        }
        if let Some(st) = &x.staged {
            checks += 1;
            let ok = selected.iter().any(|e| matches!(&e.event, DetectionEvent::Reading(ReadingEvent::Staged { passage }) if fmt_ref(passage) == *st));
            if !ok {
                fail(format!("{st} not staged"));
            }
        }
        if let Some(sw) = &x.switch {
            checks += 1;
            let got: Vec<String> = selected
                .iter()
                .filter_map(|e| {
                    if let DetectionEvent::TranslationSwitch { code } = &e.event {
                        Some(code.to_string())
                    } else {
                        None
                    }
                })
                .collect();
            if sw.is_empty() {
                m.spurious_switches += got.len();
                if !got.is_empty() {
                    fail(format!("unexpected switch {got:?}"));
                }
            } else {
                m.switches_expected += 1;
                if got.iter().any(|g| g == sw) {
                    m.switches_right += 1;
                } else {
                    fail(format!("switch {got:?}, wanted {sw}"));
                }
            }
        }
        if let Some(u) = x.unavailable {
            checks += 1;
            let got = selected
                .iter()
                .any(|e| matches!(e.event, DetectionEvent::TranslationUnavailable { .. }));
            if got != u {
                fail(format!("unavailable notice {got}, wanted {u}"));
            }
        }
        if let Some(max) = x.history_max {
            checks += 1;
            let n = s.detector.history().count();
            if n > max {
                fail(format!("history {n} > {max}"));
            }
        }
        if let Some(max) = x.buffer_max {
            checks += 1;
            if s.buffer_max > max {
                fail(format!("reading buffer peaked at {} > {max}", s.buffer_max));
            }
        }
    }
    // Metrics.
    let all_cards: Vec<(Millis, Passage)> = s
        .log
        .iter()
        .filter_map(|l| {
            if let DetectionEvent::Direct(c) = &l.emitted.event {
                Some((l.t_ms, c.passage))
            } else {
                None
            }
        })
        .collect();
    let withdrawn: Vec<Passage> = s
        .log
        .iter()
        .filter_map(|l| {
            if let DetectionEvent::Withdrawn { passage } = l.emitted.event {
                Some(passage)
            } else {
                None
            }
        })
        .collect();
    let kept: Vec<Passage> = all_cards
        .iter()
        .map(|(_, p)| *p)
        .filter(|p| !withdrawn.contains(p))
        .collect();
    m.direct_emitted = kept.len();
    m.direct_true = kept.iter().filter(|p| labelled.contains(p)).count();
    labelled.sort_by_key(|p| (p.book, p.chapter, p.start, p.end));
    labelled.dedup();
    m.direct_labelled = labelled.len();
    m.direct_found = labelled.iter().filter(|p| kept.contains(p)).count();
    let reading_labels: Vec<Passage> = case
        .expect
        .iter()
        .filter_map(|x| x.reading.as_deref().and_then(parse_ref))
        .collect();
    let live_labels: Vec<Passage> = case
        .expect
        .iter()
        .filter_map(|x| x.live.as_deref().and_then(parse_ref))
        .collect();
    m.false_auto_presents = s
        .live_changes
        .iter()
        .filter_map(|(_, p)| *p)
        .filter(|p| !labelled.contains(p) && !reading_labels.contains(p) && !live_labels.contains(p))
        .filter(|p| !case.events.iter().any(|e| matches!(e, Event::Operator { reference: Some(r), .. } if parse_ref(r) == Some(*p))))
        .count();
    let mut us = s.partial_us.clone();
    us.sort_unstable();
    m.compute_us = [
        percentile(&us, 0.50),
        percentile(&us, 0.95),
        percentile(&us, 0.99),
    ];
    m.peak_buffer_bytes = s.buffer_max;
    m.end_history = s.detector.history().count();
    m.panics = s.panics;
    if s.panics > 0 {
        failures.push(format!("{} panic(s)", s.panics));
    }
    Report {
        name: case.meta.name.clone(),
        failures,
        checks,
        metrics: m,
    }
}

/// Load and run every case under `dir` (a case directory, or a directory of case directories).
pub fn run_dir(dir: &Path) -> Result<Vec<Report>, ReplayError> {
    if dir.join("meta.json").exists() {
        return Ok(vec![run_case(&Case::load(dir)?)]);
    }
    let mut dirs: Vec<_> = std::fs::read_dir(dir)
        .map_err(|source| ReplayError::Io {
            path: dir.display().to_string(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("meta.json").exists())
        .collect();
    dirs.sort();
    dirs.iter()
        .map(|d| Case::load(d).map(|c| run_case(&c)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_round_trip() {
        let p = parse_ref("ROM 8:28-30").unwrap();
        assert_eq!(fmt_ref(&p), "ROM 8:28-30");
        assert_eq!(parse_ref("1KI 18:6").unwrap().book, 11);
        assert!(parse_ref("XXX 1:1").is_none());
    }

    #[test]
    fn formats_parse() {
        let e: Event = serde_json::from_str(
            r#"{ "t_ms": 1000, "kind": "partial", "utt": 7, "seq": 3, "text": "Obadiah" }"#,
        )
        .unwrap();
        assert_eq!(e.t_ms(), 1000);
        let e: Event = serde_json::from_str(r#"{ "t_ms": 60000, "kind": "operator", "action": "present", "ref": "1KI 18:6", "translation": "KJV" }"#).unwrap();
        assert!(matches!(
            e,
            Event::Operator {
                reference: Some(_),
                ..
            }
        ));
        let x: Expect = serde_json::from_str(
            r#"{ "after": "utt:7", "list": "direct", "must_not": [{ "book": "OBA" }] }"#,
        )
        .unwrap();
        assert_eq!(x.must_not.len(), 1);
        let x: Expect =
            serde_json::from_str(r#"{ "window_ms": [0, 54000], "live_changes": { "max": 1 } }"#)
                .unwrap();
        assert_eq!(x.live_changes, Some(Max { max: 1 }));
    }

    fn case(events: &[&str], expect: &[&str]) -> Case {
        Case {
            meta: Meta {
                format: FORMAT.to_owned(),
                name: "t".to_owned(),
                language: en(),
                primary_translation: "KJV".to_owned(),
                installed: vec!["KJV".to_owned()],
                settings: MetaSettings {
                    auto: true,
                    ..MetaSettings::default()
                },
                source: String::new(),
                duration_ms: 0,
            },
            events: events
                .iter()
                .map(|e| serde_json::from_str(e).unwrap())
                .collect(),
            expect: expect
                .iter()
                .map(|e| serde_json::from_str(e).unwrap())
                .collect(),
        }
    }

    const JOHN: &str = r#"{ "t_ms": 1000, "kind": "final", "utt": 1, "text": "John 3:16" }"#;

    #[test]
    fn a_guard_that_cannot_match_fails_instead_of_passing() {
        // A typo in a must_not pattern used to make the guard pass forever.
        for guard in [r#"{ "book": "OBD" }"#, r#""JHN 3.16""#, r#""JOHN 3:16""#] {
            let line = format!(r#"{{ "after": "utt:1", "must_not": [{guard}] }}"#);
            let r = run_case(&case(&[JOHN], &[&line]));
            assert!(!r.passed(), "{guard} passed");
        }
        let r = run_case(&case(&[JOHN], &[r#"{ "must_not": [{ "book": "JHN" }] }"#]));
        assert!(!r.passed());
        let r = run_case(&case(&[JOHN], &[r#"{ "must_not": [{ "book": "OBA" }] }"#]));
        assert!(r.passed(), "{:?}", r.failures);
    }

    #[test]
    fn misspelt_expectation_keys_are_rejected() {
        assert!(
            serde_json::from_str::<Expect>(r#"{ "after": "utt:1", "must_no": ["JHN 3:16"] }"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<Expect>(r#"{ "at_end": true, "live_change": { "max": 0 } }"#)
                .is_err()
        );
    }

    #[test]
    fn live_changes_without_a_window_covers_the_whole_replay() {
        let r = run_case(&case(&[JOHN], &[r#"{ "live_changes": { "max": 0 } }"#]));
        assert!(!r.passed(), "Live changed once; max 0 must fail");
        let r = run_case(&case(&[JOHN], &[r#"{ "live_changes": { "max": 1 } }"#]));
        assert!(r.passed(), "{:?}", r.failures);
    }

    #[test]
    fn invalid_cases_fail_without_panicking() {
        let mut c = case(&[JOHN], &[]);
        c.meta.primary_translation = "PorBLivre".to_owned();
        assert!(!run_case(&c).passed());
        let c = case(
            &[r#"{ "t_ms": 1, "kind": "operator", "action": "presnt", "ref": "JHN 3:16" }"#],
            &[],
        );
        assert!(!run_case(&c).passed());
        let c = case(
            &[r#"{ "t_ms": 1, "kind": "operator", "action": "present", "ref": "John 3:16" }"#],
            &[],
        );
        assert!(!run_case(&c).passed());
    }
}
