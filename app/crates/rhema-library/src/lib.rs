//! What Rhema gets for itself after it is installed (06-data §6): the other Bibles, the hymnals and
//! the files that find verses by meaning.
//!
//! One folder on the internet holds a short notice, `latest.json`, and the files it names. A
//! published file never changes: something new is a new name, and the notice is replaced last. A
//! file is used only when it is exactly the one the notice describes, and a download that was cut
//! off goes on where it stopped.

#![forbid(unsafe_code)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

pub use rhema_web::Site;
use rhema_web::{GetError, Getter, Take};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const NOTICE: &str = "latest.json";
/// The layout of the notice. A newer one needs a newer Rhema.
const FORMAT: u32 = 1;
const MAX_NOTICE: usize = 1024 * 1024;
const MAX_FILE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub format: u32,
    /// Goes up by one with every update.
    pub version: u32,
    /// "2026-12-31"
    pub date: String,
    pub files: Vec<Entry>,
    /// The hymnals' own notice, for the song library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hymnals: Option<serde_json::Value>,
    /// The list of singers. Not among the files, where the first Rhemas would not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub singers: Option<Entry>,
}

impl Notice {
    /// Every file it names.
    pub fn all(&self) -> impl Iterator<Item = &Entry> {
        self.files.iter().chain(&self.singers)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub kind: Kind,
    /// "NIV"; the file's own name for the rest.
    pub name: String,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

/// In the order they are fetched: what a service needs most comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Bible,
    Hymnals,
    /// The model that finds verses by meaning, and its index.
    Model,
    Index,
    /// Singers and the titles of their songs.
    Singers,
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// Worth trying again by itself.
    #[error("Rhema can't reach its library right now.")]
    Unreachable(#[source] GetError),
    #[error("A download was damaged. ({0})")]
    Damaged(String),
    #[error("These files need a newer version of Rhema.")]
    TooNew,
    #[error("The files can't be saved on this computer. ({0})")]
    Disk(#[from] io::Error),
}

impl From<GetError> for LibraryError {
    fn from(e: GetError) -> Self {
        match e {
            GetError::Save(e) => Self::Disk(e),
            e => Self::Unreachable(e),
        }
    }
}

fn damaged(e: impl std::fmt::Display) -> LibraryError {
    LibraryError::Damaged(e.to_string())
}

/// Not a path, not hidden, and nothing a web address would need to escape.
fn plain(file: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-._".contains(c);
    !file.is_empty() && !file.starts_with('.') && file.chars().all(ok) && file != NOTICE
}

/// Reads and checks a notice.
pub fn read_notice(bytes: &[u8]) -> Result<Notice, LibraryError> {
    let mut v: serde_json::Value = serde_json::from_slice(bytes).map_err(damaged)?;
    // Looked at first, because the rest may have changed.
    if v.get("format").and_then(serde_json::Value::as_u64) > Some(u64::from(FORMAT)) {
        return Err(LibraryError::TooNew);
    }
    // A kind of file this Rhema has never heard of is for a newer one.
    if let Some(files) = v.get_mut("files").and_then(serde_json::Value::as_array_mut) {
        files.retain(|f| f.get("kind").is_none_or(|k| !k.is_string() || Kind::deserialize(k).is_ok()));
    }
    let mut n: Notice = serde_json::from_value(v).map_err(damaged)?;
    for f in n.all() {
        let sum = f.sha256.len() == 64 && f.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        if !plain(&f.file) || !plain(&f.name) || !sum || f.bytes == 0 || f.bytes > MAX_FILE {
            return Err(damaged(format_args!("the notice about {:?}", f.name)));
        }
    }
    n.files.sort_by_key(|f| f.kind);
    Ok(n)
}

struct Notebook(Vec<u8>);

impl Take for Notebook {
    fn restart(&mut self) -> io::Result<()> {
        self.0.clear();
        Ok(())
    }
    fn piece(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.0.len() + bytes.len() > MAX_NOTICE {
            return Err(io::Error::other("the notice is too big"));
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}

/// The unfinished file, and who to tell how far it is.
struct Part<'a> {
    file: File,
    size: u64,
    most: u64,
    progress: &'a mut dyn FnMut(u64),
}

impl Take for Part<'_> {
    fn restart(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.rewind()?;
        self.size = 0;
        Ok(())
    }
    fn piece(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.size += bytes.len() as u64;
        if self.size > self.most {
            // Never more than was announced; the check afterwards refuses it.
            return Ok(());
        }
        self.file.write_all(bytes)?;
        (self.progress)(self.size);
        Ok(())
    }
}

fn is(path: &Path, e: &Entry) -> io::Result<bool> {
    let mut f = match File::open(path) {
        Ok(f) if f.metadata()?.len() == e.bytes => f,
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut h = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let sum: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(sum.eq_ignore_ascii_case(&e.sha256))
}

/// The library on the internet and its copy in `dir`.
pub struct Library {
    dir: PathBuf,
    site: Site,
    getter: Getter,
}

impl Library {
    pub fn new(dir: PathBuf, site: Site, agent: &str) -> Result<Self, LibraryError> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, site, getter: Getter::new(agent)? })
    }

    pub async fn latest(&self) -> Result<Notice, LibraryError> {
        let mut book = Notebook(Vec::new());
        self.getter.get(&self.site, NOTICE, 0, &mut book).await?;
        read_notice(&book.0)
    }

    /// Whether `e` is here already, whole and undamaged.
    pub fn has(&self, e: &Entry) -> Result<bool, LibraryError> {
        Ok(is(&self.dir.join(&e.file), e)?)
    }

    /// Brings `e` here. `progress` hears how much of it is here.
    pub async fn fetch(&self, e: &Entry, progress: &mut dyn FnMut(u64)) -> Result<PathBuf, LibraryError> {
        let to = self.dir.join(&e.file);
        let part = self.dir.join(format!("{}.part", e.file));
        // Not `append`: Windows then refuses to empty the file when it has to start over.
        let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(&part)?;
        let mut size = file.metadata()?.len();
        if size > e.bytes {
            file.set_len(0)?;
            size = 0;
        }
        file.seek(SeekFrom::Start(size))?;
        progress(size);
        let mut take = Part { file, size, most: e.bytes, progress };
        if size < e.bytes {
            self.getter.get(&self.site, &e.file, size, &mut take).await?;
        }
        take.file.sync_all()?;
        drop(take);
        if !is(&part, e)? {
            fs::remove_file(&part)?;
            return Err(damaged(&e.name));
        }
        fs::rename(&part, &to)?;
        Ok(to)
    }

    /// Notes that everything in `n` is here.
    pub fn finished(&self, n: &Notice) -> Result<(), LibraryError> {
        let part = self.dir.join("installed.part");
        fs::write(&part, serde_json::to_vec_pretty(n).map_err(damaged)?)?;
        fs::rename(&part, self.dir.join(INSTALLED))?;
        Ok(())
    }
}

const INSTALLED: &str = "installed.json";

/// The notice of the last update that was finished in `dir`.
pub fn installed(dir: &Path) -> Option<Notice> {
    read_notice(&fs::read(dir.join(INSTALLED)).ok()?).ok()
}

/// Something to publish.
pub struct Item {
    pub kind: Kind,
    pub name: String,
    /// What the file is called before its own mark is put in: "bible-NIV.rhbible".
    pub file: String,
    pub bytes: Vec<u8>,
}

/// Puts the next version in `folder`, ready to be copied to the internet: the files first, the
/// notice last.
pub fn publish(folder: &Path, date: &str, items: &[Item], hymnals: Option<serde_json::Value>) -> Result<Notice, LibraryError> {
    fs::create_dir_all(folder)?;
    let version = match fs::read(folder.join(NOTICE)) {
        Ok(b) => read_notice(&b)?.version + 1,
        Err(e) if e.kind() == io::ErrorKind::NotFound => 1,
        Err(e) => return Err(e.into()),
    };
    let (mut files, mut singers) = (Vec::new(), None);
    for i in items {
        let sha256: String = Sha256::digest(&i.bytes).iter().map(|b| format!("{b:02x}")).collect();
        let file = match i.file.rsplit_once('.') {
            Some((stem, end)) => format!("{stem}-{}.{end}", &sha256[..12]),
            None => format!("{}-{}", i.file, &sha256[..12]),
        };
        let e = Entry { kind: i.kind, name: i.name.clone(), file, bytes: i.bytes.len() as u64, sha256 };
        let path = folder.join(&e.file);
        if !is(&path, &e)? {
            if path.exists() {
                return Err(damaged(format_args!("{} is there already and is something else", e.file)));
            }
            fs::write(&path, &i.bytes)?;
        }
        if e.kind == Kind::Singers {
            singers = Some(e);
        } else {
            files.push(e);
        }
    }
    let notice = Notice { format: FORMAT, version, date: date.to_owned(), files, hymnals, singers };
    let bytes = serde_json::to_vec_pretty(&notice).map_err(damaged)?;
    let notice = read_notice(&bytes)?;
    let part = folder.join("latest.part");
    fs::write(&part, bytes)?;
    fs::rename(&part, folder.join(NOTICE))?;
    Ok(notice)
}

#[cfg(test)]
mod tests;
