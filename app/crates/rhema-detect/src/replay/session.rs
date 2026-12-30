//! [`Session`]: the real actor and the real `Core` on a replay clock.

use super::*;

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
            if let Some(input) = e.core_input(self.core.seen()) {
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

pub(super) fn reason_name(r: Reason) -> &'static str {
    match r {
        Reason::ExactVerse => "exact_verse",
        Reason::Phrase { .. } => "phrase",
        Reason::KeyTerms { .. } => "key_terms",
        Reason::PassageBeingRead => "passage_being_read",
        Reason::Introduced => "introduced",
    }
}

pub(super) fn pattern_matches(p: &Pattern, x: &Passage) -> bool {
    match p {
        Pattern::Ref(s) => parse_ref(s).is_some_and(|r| r == *x),
        Pattern::Book { book, chapter } => {
            canon::book_by_usfm(book).is_some_and(|b| b.number == x.book)
                && chapter.is_none_or(|c| c == x.chapter)
        }
    }
}
