//! Atomic document writes and bounded document reads (DATA-53–55).
//!
//! Write: validate → temp file in the destination's own directory (never `%TEMP%`, a cross-volume
//! rename is not atomic) → write, flush, fsync → copy the permission bits of an existing regular
//! destination → rename over it (retrying Windows sharing violations for ~1 s) → fsync the
//! directory. On any failure the prior file is untouched and the temp file is removed.
//!
//! Rust's `std::fs` already turns long Windows paths into `\\?\` verbatim paths when needed, and
//! `fs::rename` maps to `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, an atomic replace on one volume.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Largest portable document (06-data §4.7).
pub const MAX_DOCUMENT: usize = 64 * 1024 * 1024;

/// Points at which a test can inject a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The temp file exists and is empty.
    Created,
    /// Half of the bytes are written (a crash mid-write).
    HalfWritten,
    /// All bytes are written and fsynced.
    Synced,
    /// About to rename over the destination.
    Replacing,
}

#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("the document is larger than {limit} bytes")]
    TooLarge { limit: usize },
    #[error("the document is not valid JSON: {0}")]
    NotJson(String),
    #[error("not a regular file")]
    NotRegular,
    #[error("the file is not valid UTF-8")]
    NotUtf8,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// DATA-53 step 1: size and JSON syntax, checked before the save dialog opens.
pub fn validate_json_document(bytes: &[u8]) -> Result<(), DocError> {
    if bytes.len() > MAX_DOCUMENT {
        return Err(DocError::TooLarge {
            limit: MAX_DOCUMENT,
        });
    }
    serde_json::from_slice::<serde::de::IgnoredAny>(bytes)
        .map_err(|e| DocError::NotJson(e.to_string()))?;
    Ok(())
}

/// Validates and atomically writes a JSON document.
pub fn write_json_document(dest: &Path, bytes: &[u8]) -> Result<(), DocError> {
    validate_json_document(bytes)?;
    write_atomic(dest, bytes)?;
    Ok(())
}

/// Atomically replaces `dest` with `bytes`.
pub fn write_atomic(dest: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_with(dest, bytes, &mut |_| Ok(()))
}

fn temp_prefix(dest: &Path) -> io::Result<String> {
    let name = dest.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "destination has no file name")
    })?;
    Ok(format!(".{name}."))
}

const TEMP_SUFFIX: &str = ".rhema-tmp";

/// [`write_atomic`] with a fault hook called at each [`Stage`]; an `Err` from the hook aborts the
/// write exactly as a real I/O error there would.
pub fn write_atomic_with(
    dest: &Path,
    bytes: &[u8],
    fault: &mut dyn FnMut(Stage) -> io::Result<()>,
) -> io::Result<()> {
    let dir = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let existing = match fs::metadata(dest) {
        Ok(m) if m.is_file() => Some(m.permissions()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination exists and is not a regular file",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let temp = dir.join(format!(
        "{}{}{TEMP_SUFFIX}",
        temp_prefix(dest)?,
        uuid::Uuid::new_v4().simple()
    ));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        let mut file = file;
        fault(Stage::Created)?;
        let half = bytes.len() / 2;
        file.write_all(bytes.get(..half).unwrap_or_default())?;
        fault(Stage::HalfWritten)?;
        file.write_all(bytes.get(half..).unwrap_or_default())?;
        file.flush()?;
        file.sync_all()?;
        fault(Stage::Synced)?;
        if let Some(p) = existing {
            file.set_permissions(p)?;
        }
        // Close before renaming (Windows refuses to rename an open file).
        drop(file);
        fault(Stage::Replacing)?;
        replace_with_retry(&temp, dest)?;
        sync_dir(&dir);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Windows: antivirus and the indexer briefly hold files open; retry sharing violation (32), lock
/// violation (33) and access denied (5) five times over about a second.
fn replace_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e)
                if cfg!(windows)
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && attempt < 5 =>
            {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

/// Removes temp files a crashed write left next to `dest`.
pub fn remove_stale_temps(dest: &Path) -> io::Result<usize> {
    let dir = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let prefix = temp_prefix(dest)?;
    let mut n = 0;
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(&prefix) && name.ends_with(TEMP_SUFFIX) && e.file_type()?.is_file() {
            fs::remove_file(e.path())?;
            n += 1;
        }
    }
    Ok(n)
}

/// DATA-55: regular file only; at most `limit + 1` bytes read; strict UTF-8; BOM stripped.
pub fn read_document(path: &Path, limit: usize) -> Result<String, DocError> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(DocError::NotRegular);
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(DocError::TooLarge { limit });
    }
    let text = String::from_utf8(bytes).map_err(|_| DocError::NotUtf8)?;
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temps(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(TEMP_SUFFIX))
            .collect()
    }

    #[test]
    fn writes_and_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("export.json");
        write_atomic(&p, b"{\"a\":1}").unwrap();
        write_atomic(&p, b"{\"a\":2}").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"{\"a\":2}");
        assert!(temps(dir.path()).is_empty());
    }

    #[test]
    fn failure_at_every_stage_keeps_the_original_and_leaves_no_temp() {
        for stage in [
            Stage::Created,
            Stage::HalfWritten,
            Stage::Synced,
            Stage::Replacing,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path().join("export.json");
            fs::write(&p, b"original").unwrap();
            let err = write_atomic_with(&p, b"new contents that never land", &mut |s| {
                if s == stage {
                    Err(io::Error::other("injected"))
                } else {
                    Ok(())
                }
            });
            assert!(err.is_err(), "{stage:?}");
            assert_eq!(fs::read(&p).unwrap(), b"original", "{stage:?}");
            assert!(
                temps(dir.path()).is_empty(),
                "{stage:?}: {:?}",
                temps(dir.path())
            );
        }
    }

    #[test]
    fn a_crash_mid_write_leaves_the_original_and_the_next_run_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("export.json");
        fs::write(&p, b"original").unwrap();
        // Simulate the process dying after half the bytes: the temp file is left behind.
        let stray = dir
            .path()
            .join(format!(".export.json.deadbeef{TEMP_SUFFIX}"));
        fs::write(&stray, b"{\"half").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"original");
        assert_eq!(remove_stale_temps(&p).unwrap(), 1);
        assert!(temps(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_permission_bits_of_the_existing_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("theme.json");
        fs::write(&p, b"{}").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
        write_atomic(&p, b"{\"x\":1}").unwrap();
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn refuses_to_replace_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub");
        fs::create_dir(&p).unwrap();
        assert!(write_atomic(&p, b"x").is_err());
        assert!(p.is_dir());
    }

    #[test]
    fn validation_happens_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.json");
        assert!(matches!(
            write_json_document(&p, b"{not json"),
            Err(DocError::NotJson(_))
        ));
        assert!(!p.exists());
    }

    #[test]
    fn bounded_strict_reads() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.json");
        fs::write(&p, "\u{feff}{\"a\":1}").unwrap();
        assert_eq!(read_document(&p, 100).unwrap(), "{\"a\":1}");
        assert!(matches!(
            read_document(&p, 4),
            Err(DocError::TooLarge { .. })
        ));
        fs::write(&p, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(read_document(&p, 100), Err(DocError::NotUtf8)));
        assert!(matches!(
            read_document(dir.path(), 100),
            Err(DocError::NotRegular)
        ));
    }
}
