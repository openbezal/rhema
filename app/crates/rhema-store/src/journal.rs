//! The session journal: `journal.sqlite3`, separate from the profile (DATA-56, §4.6, STT-60–69).
//!
//! Every final segment and every queue/detection/suggestion snapshot and Live present/clear is
//! committed in its own transaction the moment it is appended (WAL, `synchronous=NORMAL`: an app
//! crash loses nothing committed), which is well inside the 1 s budget of STT-62.
//!
//! A session without `ended_at` is offered for recovery on the next launch. New session is
//! review → optional export → one transaction that closes the old session and opens the new one.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;

use crate::clock;
use crate::documents::{
    DetectionEntry, KIND_SESSION, LiveLogEntry, QueueEntry, SessionDocument, SessionMeta,
    SuggestionEntry, TranscriptEntry, VERSION,
};

pub const JOURNAL_FILE: &str = "journal.sqlite3";
const USER_VERSION: i64 = 1;
/// Ended sessions kept for the Past sessions view (STT-68).
pub const KEEP_ENDED: usize = 100;

const SCHEMA: &str = "
CREATE TABLE sessions (id TEXT PRIMARY KEY, title TEXT, started_at TEXT NOT NULL,
  ended_at TEXT, end_reason TEXT CHECK (end_reason IN ('new_session','clean_quit','recovered_new')),
  app_version TEXT NOT NULL);
CREATE TABLE segments (session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,
  audio_start_ms INTEGER, audio_end_ms INTEGER, wall_at TEXT NOT NULL, text TEXT NOT NULL,
  confidence REAL, replayed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (session_id, seq)) WITHOUT ROWID;
CREATE TABLE events (session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,
  wall_at TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN
    ('queue_snapshot','detections_snapshot','suggestions_snapshot','live_present','live_clear')),
  payload TEXT NOT NULL CHECK (json_valid(payload)), PRIMARY KEY (session_id, seq)) WITHOUT ROWID;
";

#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error("journal database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("journal file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("the journal is unreadable: {0}")]
    Unreadable(String),
    #[error("session {0} is not open")]
    NotOpen(String),
    #[error("no such session {0}")]
    NoSession(String),
    #[error("journal payload error: {0}")]
    Payload(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    NewSession,
    CleanQuit,
    RecoveredNew,
}

impl EndReason {
    fn as_str(self) -> &'static str {
        match self {
            EndReason::NewSession => "new_session",
            EndReason::CleanQuit => "clean_quit",
            EndReason::RecoveredNew => "recovered_new",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    QueueSnapshot,
    DetectionsSnapshot,
    SuggestionsSnapshot,
    LivePresent,
    LiveClear,
}

impl EventKind {
    fn as_str(self) -> &'static str {
        match self {
            EventKind::QueueSnapshot => "queue_snapshot",
            EventKind::DetectionsSnapshot => "detections_snapshot",
            EventKind::SuggestionsSnapshot => "suggestions_snapshot",
            EventKind::LivePresent => "live_present",
            EventKind::LiveClear => "live_clear",
        }
    }
    fn is_snapshot(self) -> bool {
        matches!(
            self,
            EventKind::QueueSnapshot
                | EventKind::DetectionsSnapshot
                | EventKind::SuggestionsSnapshot
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub title: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub end_reason: Option<String>,
    pub app_version: String,
}

/// A new session to open.
#[derive(Clone, Debug, PartialEq)]
pub struct NewSession {
    pub id: String,
    pub title: Option<String>,
    pub started_at: String,
    pub app_version: String,
}

impl NewSession {
    /// UUIDv7 id (STT-60), started now.
    pub fn now(title: Option<String>, app_version: &str) -> Self {
        Self {
            id: uuid::Uuid::now_v7().to_string(),
            title,
            started_at: clock::now(),
            app_version: app_version.into(),
        }
    }
}

/// One final transcript segment.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub audio_start_ms: Option<i64>,
    pub audio_end_ms: Option<i64>,
    pub wall_at: String,
    pub text: String,
    pub confidence: Option<f64>,
}

/// Everything journaled for one session, with snapshots resolved to the latest of each kind.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionContent {
    pub session: SessionRow,
    pub transcript: Vec<TranscriptEntry>,
    pub queue: Vec<QueueEntry>,
    pub detections: Vec<DetectionEntry>,
    pub suggestions: Vec<SuggestionEntry>,
    pub live_log: Vec<LiveLogEntry>,
    /// Journaled queue/detection/suggestion/Live entries that could not be read and were left out.
    pub unreadable: usize,
}

/// What the Recovery prompt says (STT-63): "Recovered Sunday 09:02: 412 transcript lines, 6 queue items."
#[derive(Clone, Debug, PartialEq)]
pub struct Recovery {
    pub session: SessionRow,
    pub transcript_lines: usize,
    pub queue_items: usize,
    pub detections: usize,
    pub suggestions: usize,
    /// Entries that could not be read and are left out.
    pub unreadable: usize,
}

/// New-session review (STT-65): counts plus the export, captured before any dialog opens.
#[derive(Clone, Debug, PartialEq)]
pub struct NewSessionReview {
    pub session_id: String,
    pub transcript_lines: usize,
    pub queue_items: usize,
    pub detections: usize,
    pub suggestions: usize,
    pub document: SessionDocument,
}

#[derive(Debug)]
pub struct Journal {
    conn: Connection,
    path: PathBuf,
}

impl Journal {
    /// Opens or creates the journal. A file that exists but is not a valid journal is reported,
    /// never recreated over.
    pub fn open(path: &Path) -> Result<Self, JournalError> {
        let exists = match fs::symlink_metadata(path) {
            Ok(m) if !m.is_file() => {
                return Err(JournalError::Unreadable("not a regular file".into()));
            }
            Ok(m) if m.len() == 0 => {
                return Err(JournalError::Unreadable("the journal file is empty".into()));
            }
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        if exists {
            check(path)?;
            let conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            configure(&conn)?;
            return Ok(Self {
                conn,
                path: path.to_path_buf(),
            });
        }
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        crate::profile::create_private_file(path)?;
        let made = (|| {
            let mut conn = Connection::open(path)?;
            configure(&conn)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", USER_VERSION)?;
            tx.commit()?;
            Ok::<_, JournalError>(conn)
        })();
        match made {
            Ok(conn) => Ok(Self {
                conn,
                path: path.to_path_buf(),
            }),
            Err(e) => {
                let _ = fs::remove_file(path);
                Err(e)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The open (not ended) session, newest first, if any.
    pub fn open_session(&self) -> Result<Option<SessionRow>, JournalError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, title, started_at, ended_at, end_reason, app_version FROM sessions WHERE ended_at IS NULL ORDER BY started_at DESC LIMIT 1",
                [],
                session_row,
            )
            .optional()?)
    }

    /// The Recovery prompt for a session left open by a crash or a non-empty quit; `None` if every
    /// session ended or no open one holds anything.
    ///
    /// The newest open session **with content** is offered, so an empty session stamped later (a
    /// crash right after launch, a clock that was ahead) never hides the service behind it.
    pub fn recovery(&self) -> Result<Option<Recovery>, JournalError> {
        let session = self
            .conn
            .query_row(
                "SELECT id, title, started_at, ended_at, end_reason, app_version FROM sessions s
                  WHERE ended_at IS NULL
                    AND (EXISTS (SELECT 1 FROM segments WHERE session_id = s.id)
                      OR EXISTS (SELECT 1 FROM events WHERE session_id = s.id))
                  ORDER BY started_at DESC LIMIT 1",
                [],
                session_row,
            )
            .optional()?;
        let Some(session) = session else {
            return Ok(None);
        };
        let c = self.load(&session.id)?;
        if c.transcript.is_empty()
            && c.queue.is_empty()
            && c.detections.is_empty()
            && c.suggestions.is_empty()
            && c.live_log.is_empty()
            && c.unreadable == 0
        {
            return Ok(None);
        }
        Ok(Some(Recovery {
            transcript_lines: c.transcript.len(),
            queue_items: c.queue.len(),
            detections: c.detections.len(),
            suggestions: c.suggestions.len(),
            unreadable: c.unreadable,
            session,
        }))
    }

    /// Opens a new session. There is only ever one open session: any other still open is ended in
    /// the same transaction (`recovered_new` if it holds anything, so it shows in Past sessions
    /// instead of staying open and invisible; `clean_quit` if empty).
    pub fn start_session(&mut self, s: &NewSession) -> Result<(), JournalError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE sessions SET ended_at = ?1, end_reason = CASE
                 WHEN EXISTS (SELECT 1 FROM segments WHERE session_id = sessions.id)
                   OR EXISTS (SELECT 1 FROM events WHERE session_id = sessions.id)
                 THEN 'recovered_new' ELSE 'clean_quit' END
              WHERE ended_at IS NULL",
            [clock::now()],
        )?;
        tx.execute(
            "INSERT INTO sessions (id, title, started_at, app_version) VALUES (?1, ?2, ?3, ?4)",
            params![s.id, s.title, s.started_at, s.app_version],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn ensure_open(conn: &Connection, id: &str) -> Result<(), JournalError> {
        let ended: Option<Option<String>> = conn
            .query_row("SELECT ended_at FROM sessions WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match ended {
            None => Err(JournalError::NoSession(id.into())),
            Some(Some(_)) => Err(JournalError::NotOpen(id.into())),
            Some(None) => Ok(()),
        }
    }

    /// Commits one final segment; returns its sequence number.
    pub fn append_segment(&mut self, session: &str, seg: &Segment) -> Result<u64, JournalError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::ensure_open(&tx, session)?;
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM segments WHERE session_id = ?1",
            [session],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO segments (session_id, seq, audio_start_ms, audio_end_ms, wall_at, text, confidence) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![session, seq, seg.audio_start_ms, seg.audio_end_ms, seg.wall_at, seg.text, seg.confidence],
        )?;
        tx.commit()?;
        Ok(u64::try_from(seq).unwrap_or(0))
    }

    /// Commits one event (snapshot or Live present/clear).
    pub fn append_event(
        &mut self,
        session: &str,
        kind: EventKind,
        wall_at: &str,
        payload: &Value,
    ) -> Result<u64, JournalError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::ensure_open(&tx, session)?;
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE session_id = ?1",
            [session],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO events (session_id, seq, wall_at, kind, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session, seq, wall_at, kind.as_str(), payload.to_string()],
        )?;
        tx.commit()?;
        Ok(u64::try_from(seq).unwrap_or(0))
    }

    /// Everything for `session`. Snapshots replace earlier ones of the same kind.
    pub fn load(&self, session: &str) -> Result<SessionContent, JournalError> {
        let row = self
            .conn
            .query_row("SELECT id, title, started_at, ended_at, end_reason, app_version FROM sessions WHERE id = ?1", [session], session_row)
            .optional()?
            .ok_or_else(|| JournalError::NoSession(session.into()))?;
        let mut stmt = self.conn.prepare("SELECT seq, audio_start_ms, text, confidence FROM segments WHERE session_id = ?1 ORDER BY seq")?;
        let transcript = stmt
            .query_map([session], |r| {
                Ok(TranscriptEntry {
                    seq: u64::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                    audio_start_ms: r.get(1)?,
                    text: r.get(2)?,
                    confidence: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // A payload that cannot be read (a writer bug, another build's shape) is left out and
        // counted. It must never make the transcript, recovery or the New-session export fail.
        let mut unreadable = 0usize;
        let mut snapshot = |kind: EventKind| -> Result<Vec<Value>, JournalError> {
            let mut stmt = self.conn.prepare(
                "SELECT payload FROM events WHERE session_id = ?1 AND kind = ?2 ORDER BY seq DESC",
            )?;
            let rows =
                stmt.query_map(params![session, kind.as_str()], |r| r.get::<_, String>(0))?;
            // Newest first: the newest snapshot that is a list wins.
            for text in rows {
                match serde_json::from_str::<Value>(&text?) {
                    Ok(Value::Array(items)) => return Ok(items),
                    _ => unreadable += 1,
                }
            }
            Ok(Vec::new())
        };
        let queue = snapshot(EventKind::QueueSnapshot)?;
        let detections = snapshot(EventKind::DetectionsSnapshot)?;
        let suggestions = snapshot(EventKind::SuggestionsSnapshot)?;
        fn entries<T: serde::de::DeserializeOwned>(
            items: Vec<Value>,
            unreadable: &mut usize,
        ) -> Vec<T> {
            items
                .into_iter()
                .filter_map(|v| {
                    let entry = serde_json::from_value(v).ok();
                    if entry.is_none() {
                        *unreadable += 1;
                    }
                    entry
                })
                .collect()
        }
        let queue = entries(queue, &mut unreadable);
        let detections = entries(detections, &mut unreadable);
        let suggestions = entries(suggestions, &mut unreadable);
        let mut stmt = self.conn.prepare("SELECT payload FROM events WHERE session_id = ?1 AND kind IN ('live_present','live_clear') ORDER BY seq")?;
        let live = stmt
            .query_map([session], |r| r.get::<_, String>(0))?
            .map(|t| Ok(serde_json::from_str::<Value>(&t?).unwrap_or(Value::Null)))
            .collect::<Result<Vec<Value>, JournalError>>()?;
        let live_log: Vec<LiveLogEntry> = entries(live, &mut unreadable);
        Ok(SessionContent {
            session: row,
            transcript,
            queue,
            detections,
            suggestions,
            live_log,
            unreadable,
        })
    }

    /// STT-65 review: counts and the `rhema.session` document, captured before any dialog.
    pub fn review(
        &self,
        session: &str,
        app_version: &str,
    ) -> Result<NewSessionReview, JournalError> {
        let c = self.load(session)?;
        Ok(NewSessionReview {
            session_id: session.into(),
            transcript_lines: c.transcript.len(),
            queue_items: c.queue.len(),
            detections: c.detections.len(),
            suggestions: c.suggestions.len(),
            document: c.to_document(app_version, &clock::now()),
        })
    }

    /// The Clear step of New session: close `current` and open `next` in **one** transaction. If it
    /// fails nothing changed; the caller clears memory and bumps the session revision only on `Ok`.
    pub fn commit_new_session(
        &mut self,
        current: &str,
        reason: EndReason,
        next: &NewSession,
    ) -> Result<(), JournalError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute(
            "UPDATE sessions SET ended_at = ?2, end_reason = ?3 WHERE id = ?1 AND ended_at IS NULL",
            params![current, clock::now(), reason.as_str()],
        )?;
        if n != 1 {
            return Err(JournalError::NotOpen(current.into()));
        }
        tx.execute(
            "INSERT INTO sessions (id, title, started_at, app_version) VALUES (?1, ?2, ?3, ?4)",
            params![next.id, next.title, next.started_at, next.app_version],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Clean quit ends the session only if it is empty; a non-empty session stays open so the next
    /// launch offers Continue (§4.6). Returns whether it was ended.
    pub fn clean_quit(&mut self, session: &str) -> Result<bool, JournalError> {
        let n = self.conn.execute(
            "UPDATE sessions SET ended_at = ?2, end_reason = 'clean_quit' WHERE id = ?1 AND ended_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM segments WHERE session_id = ?1)
               AND NOT EXISTS (SELECT 1 FROM events WHERE session_id = ?1)",
            params![session, clock::now()],
        )?;
        Ok(n == 1)
    }

    /// Ended sessions, newest first (Past sessions view).
    pub fn past_sessions(&self) -> Result<Vec<SessionRow>, JournalError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, started_at, ended_at, end_reason, app_version FROM sessions WHERE ended_at IS NOT NULL ORDER BY started_at DESC",
        )?;
        Ok(stmt
            .query_map([], session_row)?
            .collect::<Result<Vec<_>, _>>()?)
    }

    /// Deletes ended sessions beyond the newest `keep`; returns how many went.
    pub fn prune_ended(&mut self, keep: usize) -> Result<usize, JournalError> {
        let old: Vec<String> = self
            .past_sessions()?
            .into_iter()
            .skip(keep)
            .map(|s| s.id)
            .collect();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for id in &old {
            tx.execute("DELETE FROM segments WHERE session_id = ?1", [id])?;
            tx.execute("DELETE FROM events WHERE session_id = ?1", [id])?;
            tx.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(old.len())
    }

    /// Removes snapshot rows superseded by a later one of the same kind.
    pub fn compact(&mut self, session: &str) -> Result<usize, JournalError> {
        let mut n = 0;
        for kind in [
            EventKind::QueueSnapshot,
            EventKind::DetectionsSnapshot,
            EventKind::SuggestionsSnapshot,
        ] {
            debug_assert!(kind.is_snapshot());
            n += self.conn.execute(
                "DELETE FROM events WHERE session_id = ?1 AND kind = ?2
                   AND seq < (SELECT MAX(seq) FROM events WHERE session_id = ?1 AND kind = ?2)",
                params![session, kind.as_str()],
            )?;
        }
        Ok(n)
    }

    /// Finalises statements and closes the connection.
    pub fn close(self) -> Result<(), JournalError> {
        self.conn.close().map_err(|(_, e)| JournalError::Sqlite(e))
    }

    #[cfg(test)]
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

impl SessionContent {
    /// The `rhema.session` export (finals only; nothing machine-local).
    pub fn to_document(&self, app_version: &str, created_at: &str) -> SessionDocument {
        SessionDocument {
            kind: KIND_SESSION.into(),
            version: VERSION,
            app_version: app_version.into(),
            created_at: created_at.into(),
            session: SessionMeta {
                id: self.session.id.clone(),
                title: self.session.title.clone(),
                started_at: self.session.started_at.clone(),
                ended_at: self.session.ended_at.clone(),
            },
            transcript: self.transcript.clone(),
            queue: self.queue.clone(),
            detections: self.detections.clone(),
            suggestions: self.suggestions.clone(),
            live_log: self.live_log.clone(),
            detection_scope: "current-snapshot".into(),
        }
    }

    /// Transcript TXT (05 §4.6): UTF-8, LF, no BOM. `offset_secs` is the local UTC offset.
    pub fn to_txt(&self, exported_at: SystemTime, offset_secs: i32) -> String {
        let started = clock::parse_rfc3339(&self.session.started_at).map_or_else(
            || self.session.started_at.clone(),
            |t| clock::local_minutes(t, offset_secs),
        );
        let mut out = format!(
            "Rhema transcript — {}\nStarted {started} (local) · Exported {}\n\n",
            self.session.title.as_deref().unwrap_or("Untitled session"),
            clock::local_minutes(exported_at, offset_secs)
        );
        for t in &self.transcript {
            let ms = t.audio_start_ms.unwrap_or(0).max(0);
            let secs = ms / 1000;
            out.push_str(&format!(
                "[{:02}:{:02}:{:02}] {}\n",
                secs / 3600,
                (secs / 60) % 60,
                secs % 60,
                t.text.replace(['\r', '\n'], " ")
            ));
        }
        out
    }
}

fn session_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: r.get(0)?,
        title: r.get(1)?,
        started_at: r.get(2)?,
        ended_at: r.get(3)?,
        end_reason: r.get(4)?,
        app_version: r.get(5)?,
    })
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_millis(2000))?;
    Ok(())
}

fn check(path: &Path) -> Result<(), JournalError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| JournalError::Unreadable(e.to_string()))?;
    let uv: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| JournalError::Unreadable(e.to_string()))?;
    if uv != USER_VERSION {
        return Err(JournalError::Unreadable(format!("schema version {uv}")));
    }
    let ok: String = conn
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|e| JournalError::Unreadable(e.to_string()))?;
    if ok != "ok" {
        return Err(JournalError::Unreadable(ok));
    }
    Ok(())
}

/// Something waiting to be journaled.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Segment(Segment),
    Event {
        kind: EventKind,
        wall_at: String,
        payload: Value,
    },
}

/// Journal health for the banner (STT-64).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JournalHealth {
    Saving,
    /// "Transcript is not being saved: <reason>"; `buffered` items wait in memory.
    NotSaving {
        reason: String,
        buffered: usize,
    },
}

/// Keeps journaling order through write failures: items queue in memory and every [`flush`]
/// (on each append, and on the app's 5 s retry timer) writes them oldest first.
///
/// [`flush`]: JournalWriter::flush
#[derive(Debug)]
pub struct JournalWriter {
    journal: Journal,
    session: String,
    pending: VecDeque<Pending>,
    health: JournalHealth,
}

impl JournalWriter {
    pub fn new(journal: Journal, session: impl Into<String>) -> Self {
        Self {
            journal,
            session: session.into(),
            pending: VecDeque::new(),
            health: JournalHealth::Saving,
        }
    }

    pub fn push(&mut self, item: Pending) -> &JournalHealth {
        self.pending.push_back(item);
        self.flush()
    }

    pub fn flush(&mut self) -> &JournalHealth {
        while let Some(item) = self.pending.front() {
            let r = match item {
                Pending::Segment(s) => self.journal.append_segment(&self.session, s).map(drop),
                Pending::Event {
                    kind,
                    wall_at,
                    payload,
                } => self
                    .journal
                    .append_event(&self.session, *kind, wall_at, payload)
                    .map(drop),
            };
            match r {
                Ok(()) => {
                    self.pending.pop_front();
                }
                Err(e) => {
                    self.health = JournalHealth::NotSaving {
                        reason: e.to_string(),
                        buffered: self.pending.len(),
                    };
                    return &self.health;
                }
            }
        }
        self.health = JournalHealth::Saving;
        &self.health
    }

    pub fn health(&self) -> &JournalHealth {
        &self.health
    }

    /// Items still waiting to be written, oldest first.
    pub fn pending(&self) -> impl Iterator<Item = &Pending> {
        self.pending.iter()
    }

    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    pub fn journal_mut(&mut self) -> &mut Journal {
        &mut self.journal
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// Switch to a new session after `commit_new_session` succeeded. Unwritten items of the old
    /// session are dropped only if none are pending; otherwise the switch is refused.
    pub fn switch_session(&mut self, id: impl Into<String>) -> Result<(), JournalError> {
        if !self.pending.is_empty() {
            return Err(JournalError::Payload(format!(
                "{} items of the old session are not saved yet",
                self.pending.len()
            )));
        }
        self.session = id.into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str) -> Pending {
        Pending::Segment(Segment {
            audio_start_ms: Some(0),
            audio_end_ms: None,
            wall_at: clock::now(),
            text: text.into(),
            confidence: None,
        })
    }

    #[test]
    fn writer_buffers_through_failures_and_keeps_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = Journal::open(&dir.path().join(JOURNAL_FILE)).unwrap();
        let s = NewSession::now(None, "1.0.0");
        j.start_session(&s).unwrap();
        let mut w = JournalWriter::new(j, s.id.clone());
        assert_eq!(w.push(seg("one")), &JournalHealth::Saving);

        // Disk full / permission error stand-in: every segment insert now fails.
        w.journal().conn().execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON segments BEGIN SELECT RAISE(ABORT, 'disk full'); END;").unwrap();
        assert!(matches!(
            w.push(seg("two")),
            JournalHealth::NotSaving { buffered: 1, .. }
        ));
        match w.push(seg("three")) {
            JournalHealth::NotSaving { reason, buffered } => {
                assert_eq!(*buffered, 2);
                assert!(reason.contains("disk full"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
        assert!(
            w.switch_session("other").is_err(),
            "unsaved items block a session switch"
        );

        // The 5 s retry after the disk recovers writes everything, in order.
        w.journal()
            .conn()
            .execute_batch("DROP TRIGGER temp.fail;")
            .unwrap();
        assert_eq!(w.flush(), &JournalHealth::Saving);
        let texts: Vec<String> = w
            .journal()
            .load(&s.id)
            .unwrap()
            .transcript
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert_eq!(texts, ["one", "two", "three"]);
    }
}
