//! Gets everything Rhema needs after it is installed (06-data §6): the other Bibles, the hymnals
//! and the files that find verses by meaning. It starts by itself the first time and never holds
//! anyone up: each part is put to use as soon as it is here, and a lost connection only means
//! going on later.
//!
//! After that it looks for a newer list of singers by itself, once a day and never during a service.
//! Everything else waits for the Update button.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rhema_bible::write::{manifest, sha256_hex, write_db};
use rhema_bible::{BibleDb, pack};
use rhema_songs::singers;
use rhema_library::{Entry, Kind, Library, LibraryError, Notice, Site, installed};
use rhema_ui::AppState;
use rhema_ui::data::DataRequest;
use rhema_ui::setup::{self as desk, Amount, Part, Stage};
use rune::AppHandle;
use serde::{Deserialize, Serialize};

use super::listen::Listen;
use super::listen::search::MeaningFiles;
use super::songs::HYMNALS_FOLDER;
use crate::bible::{Found, LiveBible, RealBible};

/// The folder in the app's data that all of it is kept in.
pub const FOLDER: &str = "library";
/// The Bible that comes with the app, beside the program or with a Mac app's other files.
const BUNDLED: &str = "KJV.rhbible";
/// Which of the files are in use. Written last, so it never names a file that is not whole.
const CURRENT: &str = "current.json";
const MAX_HYMNALS: u64 = 256 * 1024 * 1024;
const MAX_SINGERS: u64 = 64 * 1024 * 1024;
const TOOL: &str = concat!("rhema ", env!("CARGO_PKG_VERSION"));
/// Waits before trying again without internet; the last one repeats.
const AGAIN: [u64; 4] = [5, 15, 30, 60];
/// How often the desk hears how far a download is.
const TELL: Duration = Duration::from_millis(100);
/// When a newer list of singers is first looked for, and how often after that.
const FIRST_LOOK: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(20) };
/// How soon after it could not be.
const LOOK_RETRY: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(60 * 60) };
const LOOK_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Current {
    bible: Option<String>,
    model: Option<String>,
    index: Option<String>,
    singers: Option<List>,
}

/// The list of singers in use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct List {
    /// Of the library it came from: an older one never replaces it.
    version: u32,
    file: String,
}

fn read_current(dir: &Path) -> Current {
    let read = || serde_json::from_slice(&std::fs::read(dir.join(CURRENT)).ok()?).ok();
    read().unwrap_or_default()
}

fn write_current(dir: &Path, c: &Current) -> std::io::Result<()> {
    let part = dir.join("current.part");
    std::fs::write(&part, serde_json::to_vec_pretty(c)?)?;
    std::fs::rename(&part, dir.join(CURRENT))
}

fn found(dir: &Path, c: &Current) -> Option<Found> {
    let file = |name: &Option<String>| name.as_ref().map(|n| dir.join(n)).filter(|p| p.is_file());
    let meaning = file(&c.model).zip(file(&c.index)).map(|(model, index)| MeaningFiles { model, index });
    Some(Found { bible: file(&c.bible)?, meaning })
}

/// What was made ready here before, if the Bible still opens.
pub fn current(dir: &Path) -> Option<Found> {
    let f = found(dir, &read_current(dir))?;
    match BibleDb::open(&f.bible) {
        Ok(_) => Some(f),
        Err(e) => {
            // Made again from the packs by the next set-up.
            tracing::error!(target: "setup", "{}: {e}", f.bible.display());
            None
        }
    }
}

fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let here = exe.parent()?;
    // Beside the program on Windows, in the `.app` on a Mac, in the package on Linux.
    ["", "../Resources", "../share/rhema"].map(|d| here.join(d).join(BUNDLED)).into_iter().find(|p| p.is_file())
}

/// Whether everything has yet to be fetched for the first time.
pub fn is_first(dir: &Path) -> bool {
    installed(dir).is_none() || read_current(dir).bible.is_none()
}

/// Makes the Bible that came with the app ready.
pub fn first(dir: &Path, pack: &Path) -> Result<Found, SetupError> {
    std::fs::create_dir_all(dir)?;
    let mut c = read_current(dir);
    c.bible = Some(make(dir, &[pack.to_owned()])?);
    write_current(dir, &c)?;
    found(dir, &c).ok_or_else(|| SetupError::Pack("the Bible was not made".into()))
}

/// Makes the database of these packs, unless it is here already. Returns its name.
fn make(dir: &Path, packs: &[PathBuf]) -> Result<String, SetupError> {
    let bytes = packs.iter().map(std::fs::read).collect::<Result<Vec<_>, _>>()?;
    let sums: String = bytes.iter().map(|b| sha256_hex(b)).collect();
    let mark = sha256_hex(format!("{}{sums}", rhema_bible::schema::SCHEMA_SQL).as_bytes());
    let name = format!("bible-{}.sqlite3", &mark[..12]);
    let path = dir.join(&name);
    if BibleDb::open(&path).is_ok() {
        return Ok(name);
    }
    let start = Instant::now();
    let texts = bytes.iter().map(|b| pack::unpack(b)).collect::<Result<Vec<_>, _>>().map_err(|e| SetupError::Pack(e.to_string()))?;
    write_db(&path, &texts, &[], &manifest(TOOL, mark, &texts, None)).map_err(|e| SetupError::Pack(e.to_string()))?;
    tracing::info!(target: "setup", "{} Bibles made ready in {} ms", texts.len(), start.elapsed().as_millis());
    Ok(name)
}

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error("The files can't be saved on this computer. ({0})")]
    Disk(#[from] std::io::Error),
    #[error("The Bibles could not be made ready. ({0})")]
    Pack(String),
}

/// Where this Rhema's Bibles come from. The default has neither: tests, and demos.
#[derive(Default)]
pub struct Source {
    pub pack: Option<PathBuf>,
    pub site: Option<Site>,
}

impl Source {
    pub fn real() -> Self {
        Self { pack: bundled(), site: site() }
    }
}

/// Where this Rhema gets its files, if anywhere: named when it was built, or for a test.
fn site() -> Option<Site> {
    let url = std::env::var("RHEMA_LIBRARY").ok().or_else(|| option_env!("RHEMA_LIBRARY").map(str::to_owned))?;
    let site = Site::parse(&url);
    if site.is_none() {
        tracing::error!(target: "setup", "RHEMA_LIBRARY is not an address files can come from");
    }
    site
}

/// The desk's end.
pub struct Setup(flume::Sender<Ask>);

enum Ask {
    /// Look for everything that is new.
    Update,
    /// Whether a service is going on.
    Quiet(bool),
}

pub struct Config {
    /// The app's data folder.
    pub data: PathBuf,
    pub site: Site,
    pub bible: Arc<LiveBible>,
    pub listen: Option<Listen>,
}

impl Setup {
    pub fn start(cfg: Config, app: AppHandle<AppState>) -> std::io::Result<Self> {
        let (tx, asked) = flume::unbounded();
        std::thread::Builder::new().name("rhema-setup".into()).spawn(move || run(cfg, app, &asked))?;
        Ok(Self(tx))
    }

    /// Looks for something new.
    pub fn update(&self) {
        let _ = self.0.send(Ask::Update);
    }

    /// Leaves the internet alone during a service, except when asked.
    pub fn quiet(&self, on: bool) {
        let _ = self.0.send(Ask::Quiet(on));
    }
}

struct Worker {
    dir: PathBuf,
    cfg: Config,
    app: AppHandle<AppState>,
    parts: [Amount; 3],
    /// A service is going on.
    quiet: bool,
    /// When to look for a newer list of singers.
    look: Instant,
}

/// Why the waiting ended.
#[derive(PartialEq, Eq)]
enum Wake {
    Asked,
    Time,
    Closed,
}

fn part(k: Kind) -> (usize, Part) {
    match k {
        Kind::Bible => (0, Part::Bibles),
        // The list of singers is small; it counts as part of the songs.
        Kind::Hymnals | Kind::Singers => (1, Part::Hymnals),
        Kind::Model | Kind::Index => (2, Part::Suggestions),
    }
}

fn run(cfg: Config, app: AppHandle<AppState>, asked: &flume::Receiver<Ask>) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => return tracing::error!(target: "setup", "set-up is off: {e}"),
    };
    let dir = cfg.data.join(FOLDER);
    let first = is_first(&dir);
    let had = installed(&dir);
    let version = had.map(|n| (n.version, n.date));
    app.update(move |s, _| {
        s.setup.stage = if first { Stage::Looking } else { Stage::Rest };
        s.setup.open = first;
        s.setup.version = version;
    });
    forget_old_bibles(&dir);
    if let Some(l) = read_current(&dir).singers {
        singers::use_file(dir.join(l.file));
    }
    let library = match Library::new(dir.clone(), cfg.site.clone(), concat!("rhema/", env!("CARGO_PKG_VERSION"))) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(target: "setup", "{e}");
            return app.update(move |s, _| s.setup.stage = Stage::Failed(e.to_string()));
        }
    };
    let mut w = Worker { dir, cfg, app, parts: Default::default(), quiet: false, look: Instant::now() + FIRST_LOOK };
    if !first && !w.rest(&rt, &library, asked) {
        return;
    }
    loop {
        let mut tries = 0;
        loop {
            match rt.block_on(w.go(&library)) {
                Ok(()) => break,
                Err(SetupError::Library(LibraryError::Unreachable(why))) => {
                    tracing::info!(target: "setup", "waiting for the internet: {why}");
                    w.stage(Stage::Offline);
                    let wait = AGAIN[tries.min(AGAIN.len() - 1)];
                    tries += 1;
                    if w.wait(asked, Instant::now() + Duration::from_secs(wait)) == Wake::Closed {
                        return;
                    }
                }
                Err(e) => {
                    tracing::error!(target: "setup", "{e}");
                    w.stage(Stage::Failed(format!("{e} Settings has a button to try again.")));
                    break;
                }
            }
        }
        if !w.rest(&rt, &library, asked) {
            return;
        }
    }
}

/// Databases that were replaced. Not while the app may have them open, so at the next start.
fn forget_old_bibles(dir: &Path) {
    let Some(now) = read_current(dir).bible else { return };
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with("bible-") && name.ends_with(".sqlite3") && name != now {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

impl Worker {
    /// Waits to be asked for an update, until `time` at most.
    fn wait(&mut self, asked: &flume::Receiver<Ask>, time: Instant) -> Wake {
        loop {
            match asked.recv_deadline(time) {
                Ok(Ask::Quiet(on)) => self.quiet = on,
                Ok(Ask::Update) => {
                    // Asked twice is asked once.
                    for a in asked.drain() {
                        if let Ask::Quiet(on) = a {
                            self.quiet = on;
                        }
                    }
                    return Wake::Asked;
                }
                Err(flume::RecvTimeoutError::Timeout) => return Wake::Time,
                Err(flume::RecvTimeoutError::Disconnected) => return Wake::Closed,
            }
        }
    }

    /// Until an update is asked for, looks for a newer list of singers now and then. `false` when
    /// Rhema closes.
    fn rest(&mut self, rt: &tokio::runtime::Runtime, library: &Library, asked: &flume::Receiver<Ask>) -> bool {
        loop {
            match self.wait(asked, self.look) {
                Wake::Asked => return true,
                Wake::Closed => return false,
                // Soon after the service, then.
                Wake::Time if self.quiet => self.look = Instant::now() + FIRST_LOOK,
                Wake::Time => {
                    self.look = Instant::now() + LOOK_AGAIN;
                    // Nobody asked, so nobody is told.
                    if let Err(e) = rt.block_on(self.look_for_singers(library)) {
                        self.look = Instant::now() + LOOK_RETRY;
                        tracing::info!(target: "setup", "no newer list of singers: {e}");
                    }
                }
            }
        }
    }

    async fn look_for_singers(&self, library: &Library) -> Result<(), SetupError> {
        let notice = library.latest().await?;
        if let Some(f) = &notice.singers {
            if !library.has(f)? {
                library.fetch(f, &mut |_| {}).await?;
            }
            self.singers(&mut read_current(&self.dir), f, notice.version)?;
        }
        Ok(())
    }

    /// Puts a list of singers to use, unless a newer one is.
    fn singers(&self, in_use: &mut Current, f: &Entry, version: u32) -> Result<(), SetupError> {
        let name = Path::new(&f.file).with_extension("txt").to_string_lossy().into_owned();
        let to = self.dir.join(&name);
        let list = List { version, file: name };
        if in_use.singers.as_ref().is_some_and(|l| l.version > version) || in_use.singers.as_ref() == Some(&list) && to.is_file() {
            return Ok(());
        }
        let bytes = pack::unsqueeze(&std::fs::read(self.dir.join(&f.file))?, MAX_SINGERS)?;
        if !std::str::from_utf8(&bytes).is_ok_and(singers::is_list) {
            return Err(LibraryError::Damaged(f.name.clone()).into());
        }
        let part = self.dir.join("singers.part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, &to)?;
        in_use.singers = Some(list);
        write_current(&self.dir, in_use)?;
        singers::use_file(to.clone());
        // Lists of earlier updates.
        let (txt, xz) = (to, self.dir.join(&f.file));
        for f in std::fs::read_dir(&self.dir)?.flatten().map(|f| f.path()) {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name.starts_with("singers-") && f != txt && f != xz {
                let _ = std::fs::remove_file(f);
            }
        }
        Ok(())
    }

    fn stage(&self, stage: Stage) {
        let parts = self.parts;
        self.app.update(move |s, _| {
            s.setup.stage = stage;
            s.setup.parts = parts;
        });
    }

    async fn go(&mut self, library: &Library) -> Result<(), SetupError> {
        self.stage(Stage::Looking);
        let had = installed(&self.dir);
        let mut notice = library.latest().await?;
        if let Some(had) = had.as_ref().filter(|h| h.version > notice.version) {
            // An older library must never undo corrections; but what is here is still made whole.
            notice = had.clone();
        }
        self.parts = Default::default();
        let mut missing = Vec::new();
        for f in notice.all() {
            let here = library.has(f)?;
            let p = &mut self.parts[part(f.kind).0];
            p.all += f.bytes;
            if here {
                p.have += f.bytes;
            } else {
                missing.push(f.clone());
            }
        }
        let new = !missing.is_empty();
        let mut in_use = read_current(&self.dir);
        for kind in [Kind::Bible, Kind::Hymnals, Kind::Singers, Kind::Model, Kind::Index] {
            for f in missing.iter().filter(|f| f.kind == kind) {
                self.fetch(library, f).await?;
            }
            let of = |k: Kind| notice.files.iter().filter(move |f| f.kind == k);
            match kind {
                Kind::Bible => self.bibles(&mut in_use, of(kind))?,
                Kind::Hymnals => {
                    let got = missing.iter().any(|f| f.kind == kind) || had.as_ref().is_none_or(|h| h.hymnals != notice.hymnals);
                    if let (true, Some(f), Some(about)) = (got, of(kind).next(), &notice.hymnals) {
                        self.hymnals(f, about)?;
                    }
                }
                // The list that came with Rhema is there if this one is no good.
                Kind::Singers => {
                    if let Some(f) = &notice.singers
                        && let Err(e) = self.singers(&mut in_use, f, notice.version)
                    {
                        tracing::error!(target: "setup", "the list of singers: {e}");
                    }
                }
                Kind::Model => {}
                Kind::Index => {
                    let names = (of(Kind::Model).next().map(|f| f.file.clone()), of(kind).next().map(|f| f.file.clone()));
                    if names != (in_use.model.clone(), in_use.index.clone()) {
                        (in_use.model, in_use.index) = names;
                        write_current(&self.dir, &in_use)?;
                        self.open(&in_use)?;
                    }
                }
            }
        }
        library.finished(&notice)?;
        self.forget(&notice);
        let (version, date) = (notice.version, notice.date);
        let parts = self.parts;
        self.app.update(move |s, _| {
            s.setup.parts = parts;
            desk::finished(s, version, date, new);
        });
        Ok(())
    }

    async fn fetch(&mut self, library: &Library, f: &Entry) -> Result<(), SetupError> {
        let (n, which) = part(f.kind);
        let before = self.parts[n].have;
        let mut told: Option<Instant> = None;
        let (app, mut parts) = (self.app.clone(), self.parts);
        let mut progress = |bytes: u64| {
            parts[n].have = before + bytes;
            if told.is_none_or(|t| t.elapsed() >= TELL) {
                told = Some(Instant::now());
                app.update(move |s, _| {
                    s.setup.stage = Stage::Getting(which);
                    s.setup.parts = parts;
                });
            }
        };
        library.fetch(f, &mut progress).await?;
        self.parts[n].have = before + f.bytes;
        Ok(())
    }

    /// Makes one database of all the packs and puts it to use.
    fn bibles<'a>(&self, in_use: &mut Current, files: impl Iterator<Item = &'a Entry>) -> Result<(), SetupError> {
        let packs: Vec<PathBuf> = files.map(|f| self.dir.join(&f.file)).collect();
        if packs.is_empty() {
            return Ok(());
        }
        self.stage(Stage::Preparing);
        let name = make(&self.dir, &packs)?;
        if in_use.bible.as_ref() != Some(&name) {
            in_use.bible = Some(name);
            write_current(&self.dir, in_use)?;
            self.open(in_use)?;
        }
        Ok(())
    }

    /// Gives the desk and listening what is in use now.
    fn open(&self, in_use: &Current) -> Result<(), SetupError> {
        let bad = |e: rhema_bible::BibleError| SetupError::Pack(e.to_string());
        let Some(f) = found(&self.dir, in_use) else { return Ok(()) };
        let bible = RealBible::open(&f.bible, f.meaning).map_err(bad)?;
        let search = bible.search().map_err(bad)?;
        self.cfg.bible.replace(bible);
        if let Some(l) = &self.cfg.listen {
            l.use_search(Box::new(search));
        }
        self.app.update(|s, _| s.services.effects.data(DataRequest::BiblesArrived));
        Ok(())
    }

    /// Puts the hymnals where the song library looks for them, and has it look.
    fn hymnals(&self, f: &Entry, about: &serde_json::Value) -> Result<(), SetupError> {
        let to = self.cfg.data.join(HYMNALS_FOLDER);
        std::fs::create_dir_all(&to)?;
        let file = pack::unsqueeze(&std::fs::read(self.dir.join(&f.file))?, MAX_HYMNALS)?;
        // Called what its own notice says; the library checked that it is a plain name.
        let part = to.join("hymnals.part");
        std::fs::write(&part, file)?;
        std::fs::rename(&part, to.join(&f.name))?;
        let part = to.join("latest.part");
        std::fs::write(&part, serde_json::to_vec_pretty(about).map_err(std::io::Error::from)?)?;
        std::fs::rename(&part, to.join(rhema_songs::hymnals::NOTICE))?;
        self.app.update(|s, _| rhema_ui::songs::pull(s));
        Ok(())
    }

    /// Files of earlier updates.
    fn forget(&self, notice: &Notice) {
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let kept = name.ends_with(".sqlite3") && name.starts_with("bible-") || name.ends_with(".json") || name.starts_with("singers-") || notice.all().any(|e| e.file == name);
            if !kept {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}
