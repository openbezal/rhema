//! Moving theme backgrounds (OUT-14): videos and animated GIFs, looping without sound.
//!
//! Each file in use is decoded once, on a thread of its own, however many outputs show it, so
//! they are always at the same moment. Everyone else only ever takes the newest picture, which
//! costs a lock: a decoder that is slow, stuck or broken can hold up nothing but itself.
//!
//! A [`Viewer`] (the outputs, the Preview monitor, the theme builder) says which files it has a
//! use for and which of those it is showing now. A file nobody shows stands still where it is;
//! one nobody has a use for is closed.

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

mod clip;
mod gif;
pub use gif::MAX_BYTES as MAX_GIF_BYTES;
#[cfg(test)]
mod tests;

/// The most a background is decoded at. Larger videos are scaled down while decoding.
pub const LARGEST: (u32, u32) = (1920, 1080);
/// The most pictures a second an output is given.
pub const FULL_RATE: Duration = Duration::from_micros(33_333);
/// How long one picture may take before the operator is told.
const STUCK: Duration = Duration::from_secs(2);
/// Falling further behind than this shifts the video in time instead of racing to catch up.
const SLIP: Duration = Duration::from_millis(250);
/// A video that stops working while it plays is opened again this often in [`REOPEN_WINDOW`].
const REOPENS: usize = 3;
const REOPEN_WINDOW: Duration = Duration::from_secs(60);

/// One decoded picture, straight-alpha RGBA8.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// A picture and its number. Numbers only grow, across all files.
#[derive(Clone, Debug)]
pub struct Step {
    pub step: u64,
    pub picture: Picture,
}

/// Reads one file, forward and round again. Lives and dies on its own thread.
pub trait Decoder {
    /// Move on by `dt` seconds of playing time and give the picture for then; `None` if it is
    /// still the last one. The first call is for the first picture.
    fn next(&mut self, dt: f64) -> Result<Option<Picture>, String>;
    /// Seconds until the next picture worth showing, when no more than one every `at_least` is
    /// wanted.
    fn wait(&self, at_least: f64) -> f64;
}

/// Opens a file, on the thread that will decode it.
pub type Opener = Arc<dyn Fn(&Path) -> Result<Box<dyn Decoder>, String> + Send + Sync>;
type Wake = Arc<dyn Fn() + Send + Sync>;

/// Why a moving background is not moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoProblem {
    Missing,
    Unplayable,
    Stuck,
}

impl VideoProblem {
    pub fn message(self) -> &'static str {
        match self {
            VideoProblem::Missing => "The video file is missing. A plain colour is showing instead.",
            VideoProblem::Unplayable => "This video can't be played on this computer. A plain colour is showing instead.",
            VideoProblem::Stuck => "The video has stopped moving. The words, Clear and Black still work.",
        }
    }
}

struct Stream {
    path: PathBuf,
    latest: Option<Step>,
    failed: Option<VideoProblem>,
    /// When the picture being decoded was started.
    busy: Option<Instant>,
}

struct View {
    wake: Wake,
    /// Least time between two pictures.
    gap: Duration,
    woken: Option<Instant>,
    /// What it has a use for, and whether it is showing it.
    files: BTreeMap<String, bool>,
}

#[derive(Default)]
struct State {
    streams: HashMap<String, Stream>,
    views: HashMap<u64, View>,
    next_view: u64,
    steps: u64,
}

impl State {
    fn is_kept(&self, asset: &str) -> bool {
        self.views.values().any(|v| v.files.contains_key(asset))
    }
    /// The shortest gap asked for by whoever is showing `asset`.
    fn gap(&self, asset: &str) -> Option<Duration> {
        self.views.values().filter(|v| v.files.get(asset) == Some(&true)).map(|v| v.gap).min()
    }
    /// Forget files nobody has a use for, except those whose thread has yet to end.
    fn tidy(&mut self) {
        let kept: Vec<String> = self.streams.keys().filter(|a| self.is_kept(a)).cloned().collect();
        self.streams.retain(|a, s| s.failed.is_none() || kept.contains(a));
    }
}

struct Shared {
    open: Opener,
    state: Mutex<State>,
    changed: Condvar,
}

/// The videos being decoded. Clones share them.
#[derive(Clone)]
pub struct Videos(Arc<Shared>);

impl Default for Videos {
    fn default() -> Self {
        Videos::with(opener())
    }
}

/// Opens any file this computer can play.
fn opener() -> Opener {
    let gpu = clip::SharedGpu::default();
    Arc::new(move |path| open(path, LARGEST, &gpu))
}

fn open(path: &Path, largest: (u32, u32), gpu: &clip::SharedGpu) -> Result<Box<dyn Decoder>, String> {
    if is_gif(path) { Ok(Box::new(gif::Gif::open(path)?)) } else { Ok(Box::new(clip::Clip::open(path, largest, gpu)?)) }
}

pub fn is_gif(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"GIF8"
}

/// The first picture of a video or GIF, at most `largest`. Blocks while it is decoded, so never
/// call it on the UI thread. An error means the file cannot be played here.
pub fn first_picture(path: &Path, largest: (u32, u32)) -> Result<Picture, String> {
    open(path, largest, &clip::SharedGpu::default())?.next(0.0)?.ok_or_else(|| "no pictures".to_owned())
}

impl Videos {
    /// With another way to open files, for tests.
    pub fn with(open: Opener) -> Videos {
        Videos(Arc::new(Shared { open, state: Mutex::default(), changed: Condvar::new() }))
    }

    /// `wake` is called from decoding threads whenever a file this viewer is showing has a new
    /// picture or a problem. It must not block.
    pub fn viewer(&self, wake: impl Fn() + Send + Sync + 'static) -> Viewer {
        let mut g = self.0.state.lock();
        g.next_view += 1;
        let id = g.next_view;
        g.views.insert(id, View { wake: Arc::new(wake), gap: FULL_RATE, woken: None, files: BTreeMap::new() });
        Viewer { videos: self.clone(), id }
    }

    /// Try `asset` again: its file has been put back.
    pub fn retry(&self, asset: &str) {
        let mut g = self.0.state.lock();
        if g.streams.get(asset).is_some_and(|s| s.failed.is_some())
            && let Some(s) = g.streams.remove(asset)
            && g.is_kept(asset)
        {
            self.start(&mut g, asset, &s.path);
        }
    }

    /// The newest picture of `asset`.
    pub fn picture(&self, asset: &str) -> Option<Step> {
        self.0.state.lock().streams.get(asset)?.latest.clone()
    }

    pub fn problem(&self, asset: &str) -> Option<VideoProblem> {
        let g = self.0.state.lock();
        let s = g.streams.get(asset)?;
        s.failed.or_else(|| s.busy.is_some_and(|t| t.elapsed() > STUCK).then_some(VideoProblem::Stuck))
    }

    /// Pictures decoded so far.
    pub fn decoded(&self) -> u64 {
        self.0.state.lock().steps
    }
    /// Files open now, including any whose decoder is stuck.
    pub fn open_files(&self) -> usize {
        self.0.state.lock().streams.values().filter(|s| s.failed.is_none()).count()
    }

    fn start(&self, g: &mut State, asset: &str, path: &Path) {
        let mut s = Stream { path: path.to_owned(), latest: None, failed: None, busy: None };
        let (videos, name, file) = (self.clone(), asset.to_owned(), path.to_owned());
        let spawned = std::thread::Builder::new().name("rhema-video".into()).spawn(move || videos.play(&name, &file));
        if spawned.is_err() {
            s.failed = Some(VideoProblem::Unplayable);
        }
        g.streams.insert(asset.to_owned(), s);
    }

    /// The life of one decoding thread.
    fn play(&self, asset: &str, path: &Path) {
        let mut decoder: Option<Box<dyn Decoder>> = None;
        let mut last = None;
        let mut reopened: Vec<Instant> = Vec::new();
        while let Some(dt) = self.turn(asset, decoder.as_deref(), &mut last) {
            let was_open = decoder.is_some();
            let next = catch_unwind(AssertUnwindSafe(|| match &mut decoder {
                Some(d) => d.next(dt),
                none => none.insert((self.0.open)(path)?).next(0.0),
            }));
            let next = next.unwrap_or_else(|_| Err("the decoder crashed".into()));
            let failed = next.is_err();
            if failed {
                let _ = catch_unwind(AssertUnwindSafe(|| drop(decoder.take())));
                reopened.retain(|t| t.elapsed() < REOPEN_WINDOW);
                if was_open && reopened.len() < REOPENS {
                    reopened.push(Instant::now());
                    last = None;
                    self.0.state.lock().streams.entry(asset.to_owned()).and_modify(|s| s.busy = None);
                    continue;
                }
            }
            self.publish(asset, path, next);
            if failed {
                return;
            }
        }
    }

    /// Wait until `asset` is due another picture. Returns the playing time since the last one,
    /// or `None` when nobody has a use for the file any more.
    fn turn(&self, asset: &str, decoder: Option<&dyn Decoder>, last: &mut Option<Instant>) -> Option<f64> {
        let mut g = self.0.state.lock();
        loop {
            if !g.is_kept(asset) {
                g.streams.remove(asset);
                return None;
            }
            let Some(gap) = g.gap(asset) else {
                *last = None; // time stands still while nobody is looking
                self.0.changed.wait(&mut g);
                continue;
            };
            let now = Instant::now();
            let dt = match decoder {
                None => Duration::ZERO,
                Some(d) => {
                    let step = Duration::from_secs_f64(d.wait(gap.as_secs_f64()).clamp(0.001, 3600.0));
                    let since = *last.get_or_insert(now);
                    if now < since + step {
                        self.0.changed.wait_until(&mut g, since + step);
                        continue;
                    }
                    let late = now - since;
                    if late > step + SLIP {
                        *last = Some(now);
                        step
                    } else {
                        let dt = step * (late.as_secs_f64() / step.as_secs_f64()) as u32;
                        *last = Some(since + dt);
                        dt
                    }
                }
            };
            if decoder.is_none() {
                *last = Some(now);
            }
            if let Some(s) = g.streams.get_mut(asset) {
                s.busy = Some(now);
            }
            return Some(dt.as_secs_f64());
        }
    }

    fn publish(&self, asset: &str, path: &Path, next: Result<Option<Picture>, String>) {
        let problem = next.is_err().then(|| if path.exists() { VideoProblem::Unplayable } else { VideoProblem::Missing });
        let mut wakes: Vec<Wake> = Vec::new();
        let (mut old, now) = (None, Instant::now());
        {
            let mut g = self.0.state.lock();
            let g = &mut *g;
            if let Some(s) = g.streams.get_mut(asset) {
                s.busy = None;
                s.failed = problem;
                match next {
                    Ok(None) => return,
                    Ok(Some(picture)) => {
                        g.steps += 1;
                        old = s.latest.replace(Step { step: g.steps, picture });
                    }
                    Err(_) => old = s.latest.take(),
                }
            }
            for v in g.views.values_mut().filter(|v| v.files.get(asset) == Some(&true)) {
                // A little early is on time: decoding threads do not wake to the microsecond.
                if problem.is_some() || v.woken.is_none_or(|t| now - t >= v.gap.mul_f32(0.8)) {
                    v.woken = Some(now);
                    wakes.push(v.wake.clone());
                }
            }
            g.tidy();
        }
        drop(old);
        wakes.iter().for_each(|w| w());
    }
}

/// Someone who shows moving backgrounds. Dropping it lets go of its files.
pub struct Viewer {
    videos: Videos,
    id: u64,
}

impl Viewer {
    /// The files this viewer has a use for, by asset id, and whether it is showing each now; no
    /// more than one picture every `gap`. Cheap when nothing changed.
    pub fn set<'a>(&self, gap: Duration, files: impl IntoIterator<Item = (&'a str, &'a Path, bool)>) {
        let mut g = self.videos.0.state.lock();
        let (mut now, mut paths) = (BTreeMap::new(), Vec::new());
        for (asset, path, showing) in files {
            *now.entry(asset.to_owned()).or_insert(false) |= showing;
            if !g.streams.contains_key(asset) {
                paths.push((asset, path));
            }
        }
        let Some(v) = g.views.get_mut(&self.id) else { return };
        if v.gap == gap && v.files == now && paths.is_empty() {
            return;
        }
        (v.gap, v.files) = (gap, now);
        for (asset, path) in paths {
            if !g.streams.contains_key(asset) {
                self.videos.start(&mut g, asset, path);
            }
        }
        g.tidy();
        drop(g);
        self.videos.0.changed.notify_all();
    }

    /// The newest picture of `asset`.
    pub fn picture(&self, asset: &str) -> Option<Step> {
        self.videos.picture(asset)
    }

    pub fn problem(&self, asset: &str) -> Option<VideoProblem> {
        self.videos.problem(asset)
    }
    pub fn retry(&self, asset: &str) {
        self.videos.retry(asset);
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let mut g = self.videos.0.state.lock();
        g.views.remove(&self.id);
        g.tidy();
        drop(g);
        self.videos.0.changed.notify_all();
    }
}
