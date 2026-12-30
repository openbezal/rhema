//! Size-based log rotation: `rhema.log` rolls to `rhema_<YYYY-MM-DD_HH-MM-SS>.log` at 5 MB, keeping
//! the 10 newest archives (REL-51). `tracing-appender`'s roller is time-based only, so this is ours.
//!
//! Rotation happens only between writes. The non-blocking writer hands over whole records, so a
//! record is never split across two files.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::stamp::archive_stamp;

pub const DEFAULT_MAX_BYTES: u64 = 5 * 1024 * 1024;
pub const DEFAULT_KEEP: usize = 10;

/// An appending log file that rotates by size.
pub struct RotatingFile {
    dir: PathBuf,
    stem: String,
    max_bytes: u64,
    keep: usize,
    /// `None` only for the instant between closing and reopening during rotation.
    file: Option<File>,
    len: u64,
    now: fn() -> SystemTime,
}

impl RotatingFile {
    /// Opens (or creates) `<dir>/<stem>.log` for appending.
    pub fn open(dir: &Path, stem: &str, max_bytes: u64, keep: usize) -> io::Result<Self> {
        Self::open_with_clock(dir, stem, max_bytes, keep, SystemTime::now)
    }

    pub(crate) fn open_with_clock(
        dir: &Path,
        stem: &str,
        max_bytes: u64,
        keep: usize,
        now: fn() -> SystemTime,
    ) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{stem}.log"));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            stem: stem.to_owned(),
            max_bytes: max_bytes.max(1),
            keep,
            file: Some(file),
            len,
            now,
        })
    }

    pub fn live_path(&self) -> PathBuf {
        self.dir.join(format!("{}.log", self.stem))
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(f) = self.file.as_mut() {
            f.flush()?;
        }
        let base = format!("{}_{}", self.stem, archive_stamp((self.now)()));
        let mut target = self.dir.join(format!("{base}.log"));
        let mut n = 1;
        while target.exists() {
            target = self.dir.join(format!("{base}-{n}.log"));
            n += 1;
        }
        let live = self.live_path();
        // Close the handle before renaming (Windows refuses to rename an open file).
        drop(self.file.take());
        let renamed = fs::rename(&live, &target);
        self.file = Some(OpenOptions::new().create(true).append(true).open(&live)?);
        renamed?;
        self.len = 0;
        self.prune()
    }

    fn prune(&self) -> io::Result<()> {
        let mut archives = archives(&self.dir, &self.stem)?;
        if archives.len() > self.keep {
            let excess = archives.len() - self.keep;
            for old in archives.drain(..excess) {
                let _ = fs::remove_file(old);
            }
        }
        Ok(())
    }
}

/// Archive files for `stem`, oldest first (names sort chronologically).
pub fn archives(dir: &Path, stem: &str) -> io::Result<Vec<PathBuf>> {
    let prefix = format!("{stem}_");
    let mut out: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".log"))
        })
        .collect();
    out.sort();
    Ok(out)
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.len > 0 && self.len + buf.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        let file = match self.file.as_mut() {
            Some(f) => f,
            None => self.file.insert(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.dir.join(format!("{}.log", self.stem)))?,
            ),
        };
        file.write_all(buf)?;
        self.len += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), Write::flush)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;
    use crate::stamp::from_epoch_ms;

    static CLOCK: AtomicI64 = AtomicI64::new(1_798_621_331_000);
    fn tick() -> SystemTime {
        from_epoch_ms(CLOCK.fetch_add(1000, Ordering::SeqCst))
    }

    #[test]
    fn rotates_by_size_and_keeps_ten() {
        let dir = tempfile::tempdir().unwrap();
        let mut f = RotatingFile::open_with_clock(dir.path(), "rhema", 100, 10, tick).unwrap();
        let line = [b'x'; 60];
        for _ in 0..30 {
            f.write_all(&line).unwrap();
        }
        let arch = archives(dir.path(), "rhema").unwrap();
        assert_eq!(arch.len(), 10, "{arch:?}");
        for a in &arch {
            let len = fs::metadata(a).unwrap().len();
            assert!(len <= 100, "archive {a:?} has {len} bytes");
            let name = a.file_name().unwrap().to_str().unwrap();
            assert!(
                name.starts_with("rhema_20") && name.ends_with(".log"),
                "{name}"
            );
        }
        assert!(fs::metadata(dir.path().join("rhema.log")).unwrap().len() <= 100);
    }

    #[test]
    fn a_record_larger_than_the_limit_is_kept_whole() {
        let dir = tempfile::tempdir().unwrap();
        let mut f = RotatingFile::open_with_clock(dir.path(), "rhema", 10, 10, tick).unwrap();
        f.write_all(&[b'y'; 50]).unwrap();
        assert_eq!(
            fs::metadata(dir.path().join("rhema.log")).unwrap().len(),
            50
        );
    }
}
