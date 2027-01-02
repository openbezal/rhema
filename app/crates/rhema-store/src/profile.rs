//! The operator profile: one revisioned SQLite file (DATA-50–52, §4.6).
//!
//! - One owner holds the only connection ([`Profile`] is `!Sync`; the app keeps it on its store
//!   actor thread).
//! - `write(expected_revision, changes)` runs in one `BEGIN IMMEDIATE` transaction, rejects a stale
//!   revision, and acks only after commit with just the changed sections.
//! - Open never "repairs" by overwriting: an existing file that is empty, not a regular file,
//!   `user_version` 0 or from the future, in journal mode off/memory, corrupt, or holding an invalid
//!   section is **unreadable**. The app then runs on in-memory defaults and never writes it.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{Map, Value};

use crate::sections::{self, Section, SectionError};

pub const PROFILE_FILE: &str = "profile.sqlite3";
const USER_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE profile_sections (section TEXT PRIMARY KEY
    CHECK (section IN ('settings','bible','outputs','themes','keyboard','network','onboarding')),
  schema INTEGER NOT NULL, value TEXT NOT NULL
    CHECK (json_valid(value) AND json_type(value) = 'object'));
CREATE TABLE profile_meta (singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  revision INTEGER NOT NULL CHECK (revision >= 0));
INSERT INTO profile_meta (singleton, revision) VALUES (1, 0);
";

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    /// "Preferences changed. Reload."
    #[error("Preferences changed. Reload. (expected revision {expected}, found {actual})")]
    RevisionMismatch { expected: u64, actual: u64 },
    #[error(transparent)]
    Invalid(#[from] SectionError),
    #[error("profile database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("profile file error: {0}")]
    Io(#[from] io::Error),
}

/// Why an existing profile cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable {
    pub path: PathBuf,
    pub reason: String,
}

/// The result of opening `profile.sqlite3`.
#[derive(Debug)]
pub enum OpenOutcome {
    /// An existing, valid profile.
    Ready(Profile),
    /// No file existed; a new empty profile was created (fresh install — offer legacy import).
    Created(Profile),
    /// Run on in-memory defaults, never write, show the banner (DATA-52).
    Unreadable(Unreadable),
}

/// All sections at one revision.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub revision: u64,
    pub sections: BTreeMap<Section, Map<String, Value>>,
}

impl Snapshot {
    pub fn get(&self, s: Section) -> Option<&Map<String, Value>> {
        self.sections.get(&s)
    }

    /// Typed read; a missing section yields its defaults.
    pub fn typed<T: serde::de::DeserializeOwned + Default>(
        &self,
        s: Section,
    ) -> Result<T, SectionError> {
        self.get(s)
            .map_or_else(|| Ok(T::default()), |m| sections::decode(s, m))
    }
}

/// Sent only after commit (DATA-51).
#[derive(Clone, Debug, PartialEq)]
pub struct WriteAck {
    pub revision: u64,
    pub changed: BTreeMap<Section, Map<String, Value>>,
}

#[derive(Debug)]
pub struct Profile {
    conn: Connection,
    path: PathBuf,
}

fn unreadable(path: &Path, reason: impl Into<String>) -> OpenOutcome {
    OpenOutcome::Unreadable(Unreadable {
        path: path.to_path_buf(),
        reason: reason.into(),
    })
}

impl Profile {
    /// Opens or creates the profile at `path`.
    pub fn open(path: &Path) -> OpenOutcome {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => match Self::create(path) {
                Ok(p) => OpenOutcome::Created(p),
                Err(e) => unreadable(path, format!("could not create the profile: {e}")),
            },
            Err(e) => unreadable(path, format!("could not read the profile: {e}")),
            Ok(m) if !m.is_file() => unreadable(path, "the profile is not a regular file"),
            Ok(m) if m.len() == 0 => unreadable(path, "the profile file is empty"),
            Ok(_) => {
                if let Err(reason) = check_readonly(path) {
                    return unreadable(path, reason);
                }
                match Self::open_rw(path) {
                    Ok(p) => OpenOutcome::Ready(p),
                    Err(e) => unreadable(path, format!("could not open the profile: {e}")),
                }
            }
        }
    }

    fn create(path: &Path) -> Result<Self, ProfileError> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        create_private_file(path)?;
        let result = (|| {
            let mut conn = Connection::open(path)?;
            configure(&conn, "FULL")?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", USER_VERSION)?;
            tx.commit()?;
            Ok(Self {
                conn,
                path: path.to_path_buf(),
            })
        })();
        if result.is_err() {
            // We created this file a moment ago; it holds no operator data.
            let _ = fs::remove_file(path);
        }
        result
    }

    fn open_rw(path: &Path) -> Result<Self, ProfileError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure(&conn, "FULL")?;
        Ok(Self {
            conn,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn revision(&self) -> Result<u64, ProfileError> {
        read_revision(&self.conn)
    }

    pub fn read(&self) -> Result<Snapshot, ProfileError> {
        let revision = read_revision(&self.conn)?;
        let sections = read_sections(&self.conn).map_err(|e| match e {
            ReadErr::Sql(e) => ProfileError::Sqlite(e),
            ReadErr::Bad(e) => ProfileError::Invalid(e),
        })?;
        Ok(Snapshot { revision, sections })
    }

    /// Writes `changes` (whole-section replacements) if the profile is still at `expected`.
    pub fn write(
        &mut self,
        expected: u64,
        changes: Vec<(Section, Map<String, Value>)>,
    ) -> Result<WriteAck, ProfileError> {
        for (s, m) in &changes {
            sections::validate(*s, m)?;
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actual = read_revision(&tx)?;
        if actual != expected {
            return Err(ProfileError::RevisionMismatch { expected, actual });
        }
        let mut changed = BTreeMap::new();
        for (s, m) in changes {
            tx.execute(
                "INSERT INTO profile_sections (section, schema, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(section) DO UPDATE SET schema = excluded.schema, value = excluded.value",
                rusqlite::params![s.as_str(), s.schema(), Value::Object(m.clone()).to_string()],
            )?;
            changed.insert(s, m);
        }
        let revision = actual + 1;
        tx.execute(
            "UPDATE profile_meta SET revision = ?1 WHERE singleton = 1",
            [i64::try_from(revision).unwrap_or(i64::MAX)],
        )?;
        tx.commit()?;
        Ok(WriteAck { revision, changed })
    }

    /// Finalises every statement and closes the connection (required before any rename on Windows).
    pub fn close(self) -> Result<(), ProfileError> {
        self.conn.close().map_err(|(_, e)| ProfileError::Sqlite(e))
    }
}

fn configure(conn: &Connection, synchronous: &str) -> rusqlite::Result<()> {
    let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "journal mode is {mode}, expected wal"
        )));
    }
    conn.pragma_update(None, "synchronous", synchronous)?;
    conn.busy_timeout(std::time::Duration::from_millis(2000))?;
    Ok(())
}

/// New files are created 0600 on Unix before SQLite touches them (its -wal/-shm copy the mode).
pub(crate) fn create_private_file(path: &Path) -> io::Result<()> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).map(drop)
}

fn read_revision(conn: &Connection) -> Result<u64, ProfileError> {
    let r: i64 = conn.query_row(
        "SELECT revision FROM profile_meta WHERE singleton = 1",
        [],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(r).unwrap_or(0))
}

enum ReadErr {
    Sql(rusqlite::Error),
    Bad(SectionError),
}

fn read_sections(conn: &Connection) -> Result<BTreeMap<Section, Map<String, Value>>, ReadErr> {
    let mut stmt = conn
        .prepare("SELECT section, value FROM profile_sections")
        .map_err(ReadErr::Sql)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(ReadErr::Sql)?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (name, text) = row.map_err(ReadErr::Sql)?;
        let section = Section::parse(&name).ok_or_else(|| {
            ReadErr::Bad(SectionError {
                section: Section::Settings,
                reason: format!("unknown section {name}"),
            })
        })?;
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
            return Err(ReadErr::Bad(SectionError {
                section,
                reason: "not a JSON object".into(),
            }));
        };
        out.insert(section, map);
    }
    Ok(out)
}

/// Every check runs on a read-only connection, so a bad file is never modified.
fn check_readonly(path: &Path) -> Result<(), String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("not a profile: {e}"))?;
    let uv: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| format!("not a profile: {e}"))?;
    if uv == 0 {
        return Err("the profile has no schema version".into());
    }
    if uv > USER_VERSION {
        return Err(format!(
            "the profile was made by a newer Rhema (schema {uv})"
        ));
    }
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if matches!(mode.to_ascii_lowercase().as_str(), "off" | "memory") {
        return Err(format!("the profile uses journal mode {mode}"));
    }
    let check: String = conn
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|e| format!("the profile is corrupt: {e}"))?;
    if check != "ok" {
        return Err(format!("the profile is corrupt: {check}"));
    }
    let meta: Option<i64> = conn
        .query_row(
            "SELECT revision FROM profile_meta WHERE singleton = 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("the profile is missing its tables: {e}"))?;
    if meta.is_none() {
        return Err("the profile has no revision".into());
    }
    let sections = read_sections(&conn).map_err(|e| match e {
        ReadErr::Sql(e) => format!("the profile is missing its tables: {e}"),
        ReadErr::Bad(e) => format!("unreadable section {e}"),
    })?;
    for (s, m) in &sections {
        sections::validate(*s, m).map_err(|e| format!("unreadable section {e}"))?;
    }
    Ok(())
}

/// "Export what I can": best-effort read of each section from an unreadable profile, read-only.
pub fn salvage(path: &Path) -> BTreeMap<Section, Map<String, Value>> {
    let mut out = BTreeMap::new();
    let Ok(conn) = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return out;
    };
    let Ok(mut stmt) = conn.prepare("SELECT section, value FROM profile_sections") else {
        return out;
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    else {
        return out;
    };
    for (name, text) in rows.flatten() {
        if let (Some(s), Ok(Value::Object(m))) =
            (Section::parse(&name), serde_json::from_str::<Value>(&text))
            && sections::validate(s, &m).is_ok()
        {
            out.insert(s, m);
        }
    }
    out
}

/// "Reset profile…": moves an unreadable profile (and its -wal/-shm) aside, never deleting it,
/// so the next [`Profile::open`] creates a fresh one. Returns where the old file went.
pub fn set_aside(path: &Path, stamp: &str) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(PROFILE_FILE);
    let mut target = path.with_file_name(format!("{name}.unreadable-{stamp}"));
    let mut n = 1;
    while target.exists() {
        target = path.with_file_name(format!("{name}.unreadable-{stamp}-{n}"));
        n += 1;
    }
    fs::rename(path, &target)?;
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", path.display()));
        if side.exists() {
            let _ = fs::rename(
                &side,
                PathBuf::from(format!("{}{suffix}", target.display())),
            );
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => unreachable!(),
        }
    }

    fn fresh(dir: &Path) -> Profile {
        match Profile::open(&dir.join(PROFILE_FILE)) {
            OpenOutcome::Created(p) => p,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn create_write_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = fresh(dir.path());
        assert_eq!(p.revision().unwrap(), 0);
        let ack = p
            .write(0, vec![(Section::Settings, obj(json!({"gain_db": 3.0})))])
            .unwrap();
        assert_eq!(ack.revision, 1);
        assert_eq!(
            ack.changed.keys().copied().collect::<Vec<_>>(),
            vec![Section::Settings]
        );
        p.close().unwrap();
        let OpenOutcome::Ready(p) = Profile::open(&dir.path().join(PROFILE_FILE)) else {
            panic!()
        };
        let snap = p.read().unwrap();
        assert_eq!(snap.revision, 1);
        assert_eq!(snap.get(Section::Settings).unwrap()["gain_db"], 3.0);
        let mode: String = p
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let sync: i64 = p
            .conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 2, "FULL");
    }

    #[cfg(unix)]
    #[test]
    fn new_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let _p = fresh(dir.path());
        let mode = fs::metadata(dir.path().join(PROFILE_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn stale_revision_is_rejected_and_nothing_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = fresh(dir.path());
        p.write(
            0,
            vec![(Section::Onboarding, obj(json!({"complete": true})))],
        )
        .unwrap();
        let err = p
            .write(
                0,
                vec![(Section::Onboarding, obj(json!({"complete": false})))],
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ProfileError::RevisionMismatch {
                expected: 0,
                actual: 1
            }
        ));
        assert!(err.to_string().starts_with("Preferences changed. Reload."));
        let snap = p.read().unwrap();
        assert_eq!(snap.revision, 1);
        assert_eq!(snap.get(Section::Onboarding).unwrap()["complete"], true);
    }

    #[test]
    fn invalid_sections_are_refused_before_the_transaction() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = fresh(dir.path());
        let err = p
            .write(
                0,
                vec![(Section::Settings, obj(json!({"confidence_threshold": 7.0})))],
            )
            .unwrap_err();
        assert!(matches!(err, ProfileError::Invalid(_)));
        assert_eq!(p.revision().unwrap(), 0);
    }

    fn assert_unreadable(path: &Path) -> String {
        let before = fs::read(path).ok();
        let reason = match Profile::open(path) {
            OpenOutcome::Unreadable(u) => u.reason,
            other => panic!("expected unreadable, got {other:?}"),
        };
        assert_eq!(
            fs::read(path).ok(),
            before,
            "an unreadable profile is never modified"
        );
        reason
    }

    #[test]
    fn corrupt_profiles_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PROFILE_FILE);

        // A19: truncated to 0 bytes.
        fs::write(&path, b"").unwrap();
        assert!(assert_unreadable(&path).contains("empty"));

        // Garbage.
        fs::write(
            &path,
            b"definitely not sqlite, but my settings might be in here",
        )
        .unwrap();
        assert_unreadable(&path);

        // A directory.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(assert_unreadable(&path).contains("regular"));
        fs::remove_dir(&path).unwrap();

        // user_version 0 (some other SQLite file).
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE t(x)").unwrap();
        }
        assert!(assert_unreadable(&path).contains("schema version"));

        // A future schema.
        {
            let c = Connection::open(&path).unwrap();
            c.pragma_update(None, "user_version", 9).unwrap();
        }
        assert!(assert_unreadable(&path).contains("newer"));
        fs::remove_file(&path).unwrap();

        // A real profile with a section a typed struct rejects.
        let mut p = fresh(dir.path());
        p.write(0, vec![(Section::Settings, obj(json!({"gain_db": 1.0})))])
            .unwrap();
        p.conn
            .execute(
                "UPDATE profile_sections SET value = '{\"gain_db\": \"loud\"}'",
                [],
            )
            .unwrap();
        p.close().unwrap();
        assert!(assert_unreadable(&path).contains("unreadable section"));

        // Salvage reads what it can without writing.
        let got = salvage(&path);
        assert!(got.is_empty());
    }

    #[test]
    fn a_damaged_page_is_unreadable_not_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PROFILE_FILE);
        let mut p = fresh(dir.path());
        p.write(
            0,
            vec![(Section::Onboarding, obj(json!({"complete": true})))],
        )
        .unwrap();
        p.conn
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        p.close().unwrap();
        let mut bytes = fs::read(&path).unwrap();
        let len = bytes.len();
        for b in bytes.iter_mut().skip(len / 2).take(len / 2) {
            *b = 0xA5;
        }
        // Keep the header so SQLite recognises the file but its pages are garbage.
        fs::write(&path, &bytes).unwrap();
        assert_unreadable(&path);
    }

    #[test]
    fn set_aside_then_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PROFILE_FILE);
        fs::write(&path, b"junk").unwrap();
        let moved = set_aside(&path, "20261230").unwrap();
        assert_eq!(fs::read(&moved).unwrap(), b"junk");
        assert!(matches!(Profile::open(&path), OpenOutcome::Created(_)));
    }

    #[test]
    fn salvage_recovers_good_sections() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PROFILE_FILE);
        let mut p = fresh(dir.path());
        p.write(
            0,
            vec![
                (Section::Settings, obj(json!({"gain_db": 2.0}))),
                (Section::Onboarding, obj(json!({"complete": true}))),
            ],
        )
        .unwrap();
        p.conn.execute("UPDATE profile_sections SET value = '{\"complete\": 5}' WHERE section = 'onboarding'", []).unwrap();
        p.close().unwrap();
        let got = salvage(&path);
        assert_eq!(
            got.keys().copied().collect::<Vec<_>>(),
            vec![Section::Settings]
        );
    }

    #[test]
    fn set_aside_takes_the_wal_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = fresh(dir.path());
        p.write(0, vec![(Section::Settings, obj(json!({"gain_db": 3.0})))])
            .unwrap();
        // What a crash leaves: the database and its WAL, with nobody holding them open.
        let dir = {
            let left = tempfile::tempdir().unwrap();
            for name in [PROFILE_FILE.to_owned(), format!("{PROFILE_FILE}-wal")] {
                fs::copy(dir.path().join(&name), left.path().join(&name)).unwrap();
            }
            drop(p);
            left
        };
        let path = dir.path().join(PROFILE_FILE);
        let moved = set_aside(&path, "20261230").unwrap();
        assert!(!dir.path().join(format!("{PROFILE_FILE}-wal")).exists());
        // The set-aside copy is still a complete database: its WAL went with it.
        let got = salvage(&moved);
        assert_eq!(got.get(&Section::Settings).unwrap()["gain_db"], 3.0);
        assert!(matches!(Profile::open(&path), OpenOutcome::Created(_)));
    }
}
