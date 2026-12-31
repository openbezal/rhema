//! Daily checked copies and restoring one (SONG-114, SONG-115).

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use time::OffsetDateTime;

use super::{SongStore, StoreError, schema, unix_ms};

/// Daily copies kept.
pub const KEEP_BACKUPS: usize = 14;

const PREFIX: &str = "songs-";
const SUFFIX: &str = ".sqlite3";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub path: PathBuf,
    /// `2026-12-31`
    pub day: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupOutcome {
    Written(PathBuf),
    /// Today's copy exists already.
    AlreadyDone(PathBuf),
}

/// `2026-12-31` in the caller's local time.
fn day(now: SystemTime, offset_secs: i32) -> String {
    let secs = unix_ms(now).div_euclid(1000) + i64::from(offset_secs);
    let d = OffsetDateTime::from_unix_timestamp(secs).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// The day in a backup's file name. Anything else in the folder is left alone.
fn day_of(path: &Path) -> Option<String> {
    let day = path
        .file_name()?
        .to_str()?
        .strip_prefix(PREFIX)?
        .strip_suffix(SUFFIX)?;
    let shape = day.len() == 10
        && day.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    shape.then(|| day.to_owned())
}

/// Daily copies, newest first.
pub fn list_backups(dir: &Path) -> io::Result<Vec<Backup>> {
    let mut out = Vec::new();
    let read = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        r => r?,
    };
    for e in read {
        let path = e?.path();
        if let Some(day) = day_of(&path)
            && path.is_file()
        {
            out.push(Backup { path, day });
        }
    }
    out.sort_by(|a, b| b.day.cmp(&a.day));
    Ok(out)
}

/// New files are 0600 on Unix before SQLite writes to them.
pub(super) fn private_file(path: &Path) -> io::Result<()> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).map(drop)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn sync(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

fn sync_dir_of(path: &Path) {
    #[cfg(unix)]
    if let Some(d) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Ok(d) = File::open(d)
    {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = (path, File::open::<&Path>);
}

/// Antivirus and the indexer hold files open for a moment on Windows.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && attempt < 5 =>
            {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            r => {
                r?;
                sync_dir_of(to);
                return Ok(());
            }
        }
    }
}

impl SongStore {
    /// Writes today's copy if there is none, checks it, then keeps the newest [`KEEP_BACKUPS`].
    /// A failed copy leaves no file behind and removes no older one.
    pub fn backup_daily(
        &self,
        dir: &Path,
        now: SystemTime,
        offset_secs: i32,
    ) -> Result<BackupOutcome, StoreError> {
        fs::create_dir_all(dir)?;
        let target = dir.join(format!("{PREFIX}{}{SUFFIX}", day(now, offset_secs)));
        if target.exists() {
            return Ok(BackupOutcome::AlreadyDone(target));
        }
        let temp = with_suffix(&target, ".tmp");
        // Left by a crash during an earlier copy.
        let _ = fs::remove_file(&temp);
        let made = (|| {
            private_file(&temp)?;
            let name = temp
                .to_str()
                .ok_or_else(|| io::Error::other("the backup folder's name is not text"))?;
            // A consistent copy of the last commit, without stopping anything.
            self.conn.execute("VACUUM INTO ?1", [name])?;
            schema::check_readonly(&temp, true).map_err(|reason| StoreError::Unreadable {
                path: temp.clone(),
                reason,
            })?;
            sync(&temp)?;
            rename(&temp, &target)?;
            Ok::<(), StoreError>(())
        })();
        if made.is_err() {
            let _ = fs::remove_file(&temp);
        }
        made?;
        for old in list_backups(dir)?.into_iter().skip(KEEP_BACKUPS) {
            fs::remove_file(old.path)?;
        }
        Ok(BackupOutcome::Written(target))
    }
}

const RESTORING: &str = ".restoring";

/// Moves a library that cannot be used (and its `-wal`/`-shm`) aside, never deleting it. Returns
/// where it went, or `None` when there was no file.
pub fn set_aside(path: &Path, stamp: &str) -> io::Result<Option<PathBuf>> {
    let mut target = with_suffix(path, &format!(".unreadable-{stamp}"));
    let mut n = 1;
    while target.exists() {
        target = with_suffix(path, &format!(".unreadable-{stamp}-{n}"));
        n += 1;
    }
    let moved = match rename(path, &target) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    // A leftover write-ahead log must never be replayed into another library.
    for side in ["-wal", "-shm"] {
        let from = with_suffix(path, side);
        if from.exists() {
            rename(&from, &with_suffix(&target, side))?;
        }
    }
    Ok(moved.then_some(target))
}

/// "Restore a backup": checks the copy, moves the present library aside, and puts the copy in its
/// place. The store must be closed. A crash part-way is finished by the next
/// [`SongStore::open`]. Returns where the old library went.
pub fn restore_backup(
    library: &Path,
    backup: &Path,
    stamp: &str,
) -> Result<Option<PathBuf>, StoreError> {
    schema::check_readonly(backup, true).map_err(|reason| StoreError::Unreadable {
        path: backup.to_path_buf(),
        reason,
    })?;
    let temp = with_suffix(library, ".restore-tmp");
    let _ = fs::remove_file(&temp);
    let ready = with_suffix(library, RESTORING);
    let copied = (|| {
        private_file(&temp)?;
        io::copy(
            &mut File::open(backup)?,
            &mut OpenOptions::new().write(true).open(&temp)?,
        )?;
        sync(&temp)?;
        rename(&temp, &ready)
    })();
    if copied.is_err() {
        let _ = fs::remove_file(&temp);
    }
    copied?;
    let old = set_aside(library, stamp)?;
    rename(&ready, library)?;
    Ok(old)
}

/// Completes a restore that a crash interrupted.
pub(super) fn finish_restore(library: &Path) -> io::Result<()> {
    let ready = with_suffix(library, RESTORING);
    if library.exists() {
        // The old library was never moved: the restore did not happen.
        if ready.exists() {
            fs::remove_file(ready)?;
        }
        return Ok(());
    }
    // Side files without their library belong to one that was moved away.
    if with_suffix(library, "-wal").exists() || with_suffix(library, "-shm").exists() {
        set_aside(library, "leftover")?;
    }
    if ready.exists() {
        rename(&ready, library)?;
    }
    Ok(())
}
