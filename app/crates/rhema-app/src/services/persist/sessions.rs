//! The session journal's state: the session being written, or the one the operator has not decided
//! about yet, and what waits in memory meanwhile (STT-60…69).

use std::path::PathBuf;
use std::time::SystemTime;

use rhema_store::clock;
use rhema_store::documents::{LiveLogEntry, SessionDocument, TranscriptEntry};
use rhema_store::journal::{
    EndReason, EventKind, JournalError, JournalHealth, NewSession, Pending, SessionContent, SessionRow,
};
use rhema_store::{Journal, JournalWriter, sanitize_filename, write_atomic, write_json_document};
use rhema_ui::data::{DataEvent, SessionCounts, SessionFormat};
use rune::LocalTime;

use super::entries;
use crate::services::Emit;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Superseded snapshots are dropped after this many entries.
const COMPACT_EVERY: usize = 200;

enum State {
    /// The journal cannot be opened; entries wait in memory.
    Closed,
    /// A session from the last run is waiting for "Continue?".
    Asking { journal: Journal, id: String },
    Writing(JournalWriter),
}

/// The copy the operator reviews and saves, taken before any window opens (STT-69).
struct Copy {
    document: SessionDocument,
    json: Result<Vec<u8>, String>,
    text: String,
    counts: SessionCounts,
}

pub struct Sessions {
    path: PathBuf,
    emit: Emit,
    state: State,
    buffer: Vec<Pending>,
    /// Entries of an older session are dropped (STT-61).
    rev: u64,
    problem: Option<String>,
    copy: Option<Copy>,
    since_compact: usize,
}

impl Sessions {
    pub fn new(path: PathBuf, emit: Emit) -> Self {
        Self {
            path,
            emit,
            state: State::Closed,
            buffer: Vec::new(),
            rev: 0,
            problem: None,
            copy: None,
            since_compact: 0,
        }
    }

    /// Opens the journal: asks about a session left open, else starts a new one.
    pub fn open(&mut self) {
        let opened = Journal::open(&self.path).and_then(|j| Ok((j.recovery()?, j)));
        let r = match opened {
            Ok((Some(found), journal)) => match journal.load(&found.session.id) {
                Ok(c) => {
                    (self.emit)(DataEvent::Recovered(counts(&c)));
                    self.state = State::Asking { journal, id: found.session.id };
                    Ok(())
                }
                Err(e) => Err(e),
            },
            Ok((None, journal)) => self.begin(journal),
            Err(e) => Err(e),
        };
        self.report(r.err().map(|e| e.to_string()));
    }

    fn begin(&mut self, mut journal: Journal) -> Result<(), JournalError> {
        let s = NewSession::now(None, VERSION);
        journal.start_session(&s)?;
        self.write_to(journal, s.id);
        Ok(())
    }

    fn write_to(&mut self, journal: Journal, id: String) {
        let mut w = JournalWriter::new(journal, id);
        for item in self.buffer.drain(..) {
            w.push(item);
        }
        self.state = State::Writing(w);
        self.report_health();
    }

    fn report_health(&mut self) {
        if let State::Writing(w) = &self.state {
            let why = match w.health() {
                JournalHealth::Saving => None,
                JournalHealth::NotSaving { reason, .. } => Some(reason.clone()),
            };
            self.report(why);
        }
    }

    /// Tells the desk when saving stops and when it works again (STT-64).
    fn report(&mut self, why: Option<String>) {
        if self.problem.is_some() != why.is_some() {
            if let Some(w) = &why {
                tracing::error!(target: "rhema::persist", "the session is not being saved: {w}");
            }
            (self.emit)(DataEvent::NotSaving(why.clone()));
        }
        self.problem = why;
    }

    pub fn needs_retry(&self) -> bool {
        self.problem.is_some()
    }

    pub fn retry(&mut self) {
        match &mut self.state {
            State::Closed => self.open(),
            State::Writing(w) => {
                w.flush();
                self.report_health();
            }
            State::Asking { .. } => {}
        }
    }

    pub fn push(&mut self, rev: u64, items: Vec<Pending>) {
        if rev < self.rev {
            return;
        }
        let State::Writing(w) = &mut self.state else {
            self.buffer.extend(items);
            return;
        };
        self.since_compact += items.len();
        for item in items {
            w.push(item);
        }
        if self.since_compact >= COMPACT_EVERY {
            self.since_compact = 0;
            let id = w.session().to_owned();
            if let Err(e) = w.journal_mut().compact(&id) {
                tracing::warn!(target: "rhema::persist", "journal cleanup failed: {e}");
            }
        }
        self.report_health();
    }

    /// Everything known about the session on screen, written or not.
    fn content(&self) -> Result<SessionContent, JournalError> {
        let (mut c, waiting): (_, Vec<&Pending>) = match &self.state {
            State::Asking { journal, id } => (journal.load(id)?, Vec::new()),
            // The journal may be what fails; the copy in memory is still worth saving.
            State::Writing(w) => (w.journal().load(w.session()).unwrap_or_else(|_| empty()), w.pending().collect()),
            State::Closed => (empty(), self.buffer.iter().collect()),
        };
        for p in waiting {
            add(&mut c, p);
        }
        Ok(c)
    }

    fn take_copy(&mut self) -> Result<&Copy, JournalError> {
        let c = self.content()?;
        let now = SystemTime::now();
        let document = c.to_document(VERSION, &clock::rfc3339(now));
        Ok(self.copy.insert(Copy {
            json: document.to_json().map_err(|e| e.to_string()),
            document,
            text: c.to_txt(now, local_offset(now)),
            counts: counts(&c),
        }))
    }

    pub fn review(&mut self, changed: bool) {
        let recovered = matches!(self.state, State::Asking { .. });
        let ev = match self.take_copy() {
            Ok(c) => DataEvent::Review { counts: c.counts.clone(), recovered, changed },
            Err(e) => DataEvent::Message(format!("The session could not be read: {e}")),
        };
        (self.emit)(ev);
    }

    pub fn capture(&mut self) {
        let ev = match self.take_copy() {
            Ok(c) => DataEvent::Captured { file_name: c.counts.file_name.clone() },
            Err(e) => DataEvent::Message(format!("The session could not be read: {e}")),
        };
        (self.emit)(ev);
    }

    pub fn export(&self, format: SessionFormat, path: &std::path::Path) {
        let written = match (&self.copy, format) {
            (None, _) => Err("there is nothing to save".to_owned()),
            (Some(c), SessionFormat::Full) => c
                .json
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|b| write_json_document(path, b).map_err(|e| e.to_string())),
            (Some(c), SessionFormat::Text) => write_atomic(path, c.text.as_bytes()).map_err(|e| e.to_string()),
        };
        (self.emit)(match written {
            Ok(()) => DataEvent::Exported(format),
            Err(e) => DataEvent::Message(format!("The file was not saved: {e}")),
        });
    }

    /// "Continue session": keeps writing to it and hands back what it holds, never Live.
    pub fn resume(&mut self) {
        let (journal, id) = match std::mem::replace(&mut self.state, State::Closed) {
            State::Asking { journal, id } => (journal, id),
            other => {
                self.state = other;
                return;
            }
        };
        match journal.load(&id) {
            Ok(c) => {
                let (session, clock_ms) = entries::restore(&c, SystemTime::now());
                // Lists made since the launch are sent again once the old ones are back on the desk.
                self.buffer.retain(|p| !is_list(p));
                self.write_to(journal, id);
                (self.emit)(DataEvent::Restored { session: Box::new(session), clock_ms });
            }
            Err(e) => {
                self.state = State::Asking { journal, id };
                (self.emit)(DataEvent::Message(format!("The last session could not be read: {e}")));
            }
        }
    }

    /// Closes the session and opens the next in one step. Only then may the desk clear (STT-65).
    pub fn commit(&mut self) {
        let recovered = matches!(self.state, State::Asking { .. });
        if let State::Writing(w) = &mut self.state {
            w.flush();
            self.report_health();
        }
        if let (Some(old), Ok(now)) = (&self.copy, self.content())
            && !same(&old.document, &now.to_document(VERSION, &old.document.created_at))
        {
            self.review(true);
            return;
        }
        match self.roll() {
            Ok(()) => (self.emit)(DataEvent::Committed { recovered }),
            Err(why) => (self.emit)(DataEvent::CommitFailed(why)),
        }
    }

    fn roll(&mut self) -> Result<(), String> {
        if let Some(why) = &self.problem {
            return Err(why.clone());
        }
        let next = NewSession::now(None, VERSION);
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Closed => Err("the session is not being saved".into()),
            State::Asking { mut journal, id } => {
                match journal.commit_new_session(&id, EndReason::RecoveredNew, &next) {
                    Ok(()) => self.write_to(journal, next.id),
                    Err(e) => {
                        self.state = State::Asking { journal, id };
                        return Err(e.to_string());
                    }
                }
                self.copy = None;
                Ok(())
            }
            State::Writing(mut w) => {
                let id = w.session().to_owned();
                let r = w
                    .journal_mut()
                    .commit_new_session(&id, EndReason::NewSession, &next)
                    .and_then(|()| w.switch_session(next.id));
                self.state = State::Writing(w);
                r.map_err(|e| e.to_string())?;
                self.copy = None;
                self.rev += 1;
                Ok(())
            }
        }
    }

    /// The desk could not clear after all, so what it sends still counts.
    pub fn kept(&mut self) {
        self.rev = self.rev.saturating_sub(1);
    }

    /// `Core` started a session: close the old one now unless [`commit`](Self::commit) already did.
    pub fn reset(&mut self, rev: u64) {
        // An undecided session is not the one that just ended.
        if rev > self.rev
            && !matches!(self.state, State::Asking { .. })
            && let Err(e) = self.roll()
        {
            tracing::error!(target: "rhema::persist", "the new session shares the old one's journal: {e}");
        }
        self.rev = rev;
    }

    /// Clean quit: an empty session ends; one with content is offered at the next launch.
    pub fn quit(mut self) {
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Writing(mut w) => {
                w.flush();
                let id = w.session().to_owned();
                if let Err(e) = w.journal_mut().clean_quit(&id) {
                    tracing::warn!(target: "rhema::persist", "the session was not closed: {e}");
                }
            }
            State::Asking { journal, id } => {
                // Undecided: whatever was heard or shown since belongs with it. Its lists stay.
                let mut w = JournalWriter::new(journal, id);
                for item in self.buffer.drain(..).filter(|p| !is_list(p)) {
                    w.push(item);
                }
            }
            State::Closed => {}
        }
    }
}

fn is_list(p: &Pending) -> bool {
    matches!(
        p,
        Pending::Event {
            kind: EventKind::QueueSnapshot | EventKind::DetectionsSnapshot | EventKind::SuggestionsSnapshot,
            ..
        }
    )
}

/// Whether the operator has seen everything they are about to clear. Paraphrases leave their list by
/// themselves and going off air adds to the Live log, so neither counts.
fn same(a: &SessionDocument, b: &SessionDocument) -> bool {
    a.transcript == b.transcript
        && a.queue.iter().map(|q| (&q.reference, q.end)).eq(b.queue.iter().map(|q| (&q.reference, q.end)))
        && a.detections.iter().map(|d| &d.reference).eq(b.detections.iter().map(|d| &d.reference))
}

fn empty() -> SessionContent {
    SessionContent {
        session: SessionRow {
            id: String::new(),
            title: None,
            started_at: clock::now(),
            ended_at: None,
            end_reason: None,
            app_version: VERSION.into(),
        },
        transcript: Vec::new(),
        queue: Vec::new(),
        detections: Vec::new(),
        suggestions: Vec::new(),
        live_log: Vec::new(),
        unreadable: 0,
    }
}

/// Adds an entry that is not on disk yet.
fn add(c: &mut SessionContent, p: &Pending) {
    fn list<T: serde::de::DeserializeOwned>(v: &serde_json::Value, into: &mut Vec<T>) {
        if let Ok(l) = serde_json::from_value(v.clone()) {
            *into = l;
        }
    }
    match p {
        Pending::Segment(s) => c.transcript.push(TranscriptEntry {
            seq: c.transcript.last().map_or(1, |t| t.seq + 1),
            audio_start_ms: s.audio_start_ms,
            text: s.text.clone(),
            confidence: s.confidence,
        }),
        Pending::Event { kind, payload, .. } => match kind {
            EventKind::QueueSnapshot => list(payload, &mut c.queue),
            EventKind::DetectionsSnapshot => list(payload, &mut c.detections),
            EventKind::SuggestionsSnapshot => list(payload, &mut c.suggestions),
            EventKind::LivePresent | EventKind::LiveClear => {
                c.live_log.extend(serde_json::from_value::<LiveLogEntry>(payload.clone()));
            }
        },
    }
}

fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn local_offset(t: SystemTime) -> i32 {
    LocalTime::at(unix_ms(t)).offset
}

fn counts(c: &SessionContent) -> SessionCounts {
    let started = clock::parse_rfc3339(&c.session.started_at).unwrap_or(SystemTime::UNIX_EPOCH);
    let title = c.session.title.clone().unwrap_or_else(|| {
        format!("Rhema {}", clock::local_minutes(started, local_offset(started)).replace(':', "."))
    });
    let name = sanitize_filename(&title, "json");
    SessionCounts {
        started_ms: unix_ms(started),
        transcript: c.transcript.len(),
        queue: c.queue.len(),
        direct: c.detections.len(),
        paraphrases: c.suggestions.len(),
        unreadable: c.unreadable,
        file_name: name.strip_suffix(".json").unwrap_or(&name).to_owned(),
    }
}
