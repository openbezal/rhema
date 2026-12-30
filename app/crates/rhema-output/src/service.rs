//! The public output API the app calls: start/stop/configure outputs, `submit(ProgramState)`,
//! status. Owns the compositor thread and the output registry (OUT-35, OUT-63, ARCH-13).
//!
//! Lock rules: the registry lock is held only to bump a generation and swap an entry; sink
//! stop + join (and so `NDIlib_send_destroy`) and channel sends happen after it is released.
//! Operations on one output run one at a time (OUT-63): each waits its turn at a per-output
//! gate (a flag, not a lock held across the SDK calls), so the old sender is always destroyed
//! before the next one with its name is created. Different outputs never wait for each other.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};
use rhema_core::{PresentRev, ProgramState};
use rhema_ndi::{AlphaMode, FrameRate, LoadOptions, NdiRuntime};
use rhema_program::{KeyedBlack, Theme};

use crate::compositor::{Binding, Cmd, Compositor, CompositorStats, LookKey, builtin_themes};
use crate::ndi_out::NdiOut;
use crate::paced::{self, OutFactory, VideoOut};
use crate::pixels_sink::{PixelsSink, TapSink};
use crate::sink::{Sink, SinkSnapshot, SinkState};

/// Stable id of a configured output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub u32);

/// Transport revision of an output, bumped on every start/stop/edit (ARCH §4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputGen(pub u64);

/// A transport factory for custom paced outputs (tests, future OMT).
pub type PacedFactory = Arc<dyn Fn() -> Result<Box<dyn VideoOut>, String> + Send + Sync>;

/// Where an output's frames go.
#[derive(Clone)]
pub enum OutputKind {
    /// An NDI sender with its own paced thread.
    Ndi { source_name: String, rate: FrameRate },
    /// A projector window or operator monitor showing a shared `Pixels`.
    Pixels(rune::Pixels),
    /// A tap that keeps the latest frame (monitors read it with [`OutputService::latest_frame`]).
    Tap,
    /// A custom paced transport.
    Paced { name: String, rate: FrameRate, factory: PacedFactory },
}

impl std::fmt::Debug for OutputKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OutputKind::Ndi { source_name, rate } => write!(f, "Ndi({source_name:?}, {}fps)", rate.fps()),
            OutputKind::Pixels(_) => f.write_str("Pixels"),
            OutputKind::Tap => f.write_str("Tap"),
            OutputKind::Paced { name, rate, .. } => write!(f, "Paced({name:?}, {}fps)", rate.fps()),
        }
    }
}

/// An output's configuration (persisted by the app; runtime status never is, OUT-65).
#[derive(Clone, Debug)]
pub struct OutputConfig {
    pub kind: OutputKind,
    pub width: u32,
    pub height: u32,
    pub alpha: AlphaMode,
    pub theme: String,
    pub keyed_black: KeyedBlack,
    /// Draw the probe stamp (latency testing only).
    pub stamp: bool,
    /// The main output: page breaks are computed against it (OUT-07).
    pub main: bool,
}

impl OutputConfig {
    pub fn ndi(name: &str, rate: FrameRate, width: u32, height: u32) -> Self {
        OutputConfig {
            kind: OutputKind::Ndi { source_name: name.into(), rate },
            width,
            height,
            alpha: AlphaMode::Straight,
            theme: crate::compositor::DEFAULT_THEME.into(),
            keyed_black: KeyedBlack::Transparent,
            stamp: false,
            main: false,
        }
    }
    pub fn pixels(px: rune::Pixels, width: u32, height: u32) -> Self {
        OutputConfig { kind: OutputKind::Pixels(px), alpha: AlphaMode::None, ..Self::ndi("", FrameRate::Fps30, width, height) }
    }
    pub fn tap(width: u32, height: u32, alpha: AlphaMode) -> Self {
        OutputConfig { kind: OutputKind::Tap, alpha, ..Self::ndi("", FrameRate::Fps30, width, height) }
    }
    fn look(&self) -> LookKey {
        LookKey {
            width: self.width,
            height: self.height,
            alpha: self.alpha,
            theme: self.theme.clone(),
            keyed_black: self.keyed_black,
            stamp: self.stamp,
        }
    }
    fn ndi_name(&self) -> Option<&str> {
        match &self.kind {
            OutputKind::Ndi { source_name, .. } => Some(source_name),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OutputError {
    #[error("resolution {0}x{1} is not supported (max 3840x2160)")]
    BadResolution(u32, u32),
    #[error("NDI source name {0:?} is already used by another output")]
    DuplicateName(String),
    #[error("NDI source name must not be empty")]
    EmptyName,
    #[error("could not start the output thread: {0}")]
    Spawn(String),
    #[error("the output service has stopped")]
    Stopped,
}

/// Observed output state (OUT-47), carrying the generation it describes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputStatus {
    pub id: OutputId,
    pub generation: OutputGen,
    pub state: SinkState,
    pub stats: SinkSnapshot,
    pub main: bool,
}

/// Compositor numbers for diagnostics and the Live monitor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositorSnapshot {
    pub renders: u64,
    pub skipped: u64,
    pub errors: u64,
    pub last_render_us: u64,
    pub frame_rev: u64,
    /// Page `page` (0-based) of `pages` for Live content at `pages_rev`.
    pub pages_rev: PresentRev,
    pub pages: u64,
    pub page: u64,
}

struct Entry {
    generation: OutputGen,
    cfg: OutputConfig,
    /// Shared with the sender thread for late-creation discard.
    current: Arc<AtomicU64>,
    sink: Option<Arc<dyn Sink>>,
    join: Option<JoinHandle<()>>,
}

/// A started sink and the thread to join when it stops (none for in-place sinks).
type SinkParts = (Arc<dyn Sink>, Option<JoinHandle<()>>);

/// A registry row copied out for status, so sinks are read after the lock is released.
type StatusRow = (OutputId, OutputGen, bool, Option<Arc<dyn Sink>>);

/// One caller's turn on an output; the next waiting caller is woken when it drops.
struct Turn<'a> {
    svc: &'a OutputService,
    id: OutputId,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.svc.busy.lock().remove(&self.id);
        self.svc.busy_cv.notify_all();
    }
}

/// Options for [`OutputService::start`].
#[derive(Clone, Debug, Default)]
pub struct ServiceOptions {
    /// How to find the NDI runtime when the first NDI output starts.
    pub ndi: LoadOptions,
}

/// The output service. Dropping it stops everything.
pub struct OutputService {
    tx: SyncSender<Cmd>,
    registry: Mutex<HashMap<OutputId, Entry>>,
    /// Outputs with a configure/stop in flight, and the wake-up for callers waiting their turn.
    busy: Mutex<HashSet<OutputId>>,
    busy_cv: Condvar,
    next_gen: AtomicU64,
    next_trace: AtomicU64,
    compositor: Option<JoinHandle<()>>,
    stats: Arc<CompositorStats>,
    dropped: AtomicU64,
    ndi_opts: LoadOptions,
    ndi_error: OnceLock<String>,
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl OutputService {
    /// Spawn the compositor thread (`rhema-compositor`).
    pub fn start(opts: ServiceOptions) -> Result<OutputService, OutputError> {
        let (tx, rx) = sync_channel::<Cmd>(256);
        let stats = Arc::new(CompositorStats::default());
        let s2 = stats.clone();
        let compositor = std::thread::Builder::new()
            .name("rhema-compositor".into())
            .spawn(move || Compositor::new(s2, builtin_themes()).run(rx))
            .map_err(|e| OutputError::Spawn(e.to_string()))?;
        Ok(OutputService {
            tx,
            registry: Mutex::new(HashMap::new()),
            busy: Mutex::new(HashSet::new()),
            busy_cv: Condvar::new(),
            next_gen: AtomicU64::new(1),
            next_trace: AtomicU64::new(1),
            compositor: Some(compositor),
            stats,
            dropped: AtomicU64::new(0),
            ndi_opts: opts.ndi,
            ndi_error: OnceLock::new(),
        })
    }

    fn send(&self, cmd: Cmd) {
        // Bounded channel (ARCH-21): overflow means the compositor is stuck; count it.
        match self.tx.try_send(cmd) {
            Ok(()) => {}
            Err(TrySendError::Full(cmd)) => {
                self.dropped.fetch_add(1, Relaxed);
                // Never drop the latest program state: block briefly for it.
                if matches!(cmd, Cmd::Submit { .. } | Cmd::Bindings(_) | Cmd::Stop) {
                    let _ = self.tx.send(cmd);
                }
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Hand the compositor a new program snapshot (from `Effect::Render`). Returns its trace id.
    pub fn submit(&self, state: Arc<ProgramState>) -> u64 {
        let trace = self.next_trace.fetch_add(1, Relaxed);
        self.submit_traced(state, trace);
        trace
    }

    /// Like [`submit`](Self::submit) with a caller-chosen trace id (from the `[LAT]` chain).
    pub fn submit_traced(&self, state: Arc<ProgramState>, trace: u64) {
        self.send(Cmd::Submit { state, trace, at: Instant::now(), epoch_ms: epoch_ms() });
    }

    /// Show page `page` of the Live content at `rev` (OUT-08). Ignored once Live moves on.
    pub fn set_page(&self, rev: PresentRev, page: usize) {
        self.send(Cmd::Page { rev, page });
    }

    /// Replace the theme set (saved themes only — drafts never reach outputs, OUT-80). Built-in
    /// and safe themes are always available.
    pub fn set_themes(&self, themes: impl IntoIterator<Item = Theme>) {
        let mut all = builtin_themes();
        for t in themes {
            all.retain(|b| b.id != t.id);
            all.push(Arc::new(t.sanitized()));
        }
        self.send(Cmd::Themes(all));
    }

    /// Register a decoded background image by asset id.
    pub fn set_image(&self, asset: impl Into<String>, pixels: rune::Pixels) {
        self.send(Cmd::Image { asset: asset.into(), pixels });
    }

    fn validate(map: &HashMap<OutputId, Entry>, id: OutputId, cfg: &OutputConfig) -> Result<(), OutputError> {
        if cfg.width == 0 || cfg.height == 0 || cfg.width > 3840 || cfg.height > 2160 {
            return Err(OutputError::BadResolution(cfg.width, cfg.height));
        }
        if let Some(name) = cfg.ndi_name() {
            if name.trim().is_empty() {
                return Err(OutputError::EmptyName);
            }
            // Every registered output counts, including one whose sender is still being
            // created: the name is reserved from the moment its configure is accepted.
            let taken = map.iter().any(|(oid, e)| *oid != id && e.cfg.ndi_name().is_some_and(|n| n.eq_ignore_ascii_case(name)));
            if taken {
                return Err(OutputError::DuplicateName(name.into()));
            }
        }
        Ok(())
    }

    /// Wait until no other operation is in flight on `id`, then hold the turn until dropped.
    fn turn(&self, id: OutputId) -> Turn<'_> {
        let mut busy = self.busy.lock();
        while busy.contains(&id) {
            self.busy_cv.wait(&mut busy);
        }
        busy.insert(id);
        Turn { svc: self, id }
    }

    fn ndi_runtime(&self) -> Result<&'static NdiRuntime, String> {
        if let Some(rt) = rhema_ndi::loader::get() {
            return Ok(rt);
        }
        rhema_ndi::loader::load(&self.ndi_opts).map_err(|e| {
            let msg = e.to_string();
            let _ = self.ndi_error.set(msg.clone());
            msg
        })
    }

    /// Start an output, or replace a running one (stop → update → start). The old transport is
    /// stopped and joined — destroying its NDI sender — before the new one is created, so the
    /// NDI name is never auto-suffixed (OUT-35). Returns the new generation.
    pub fn configure(&self, id: OutputId, cfg: OutputConfig) -> Result<OutputGen, OutputError> {
        let _turn = self.turn(id);
        let generation = OutputGen(self.next_gen.fetch_add(1, Relaxed));
        // 1. Under the lock: validate, bump generation, detach the old session.
        let (old_sink, old_join, current) = {
            let mut map = self.registry.lock();
            Self::validate(&map, id, &cfg)?;
            let e = map.entry(id).or_insert_with(|| Entry { generation, cfg: cfg.clone(), current: Arc::new(AtomicU64::new(generation.0)), sink: None, join: None });
            e.generation = generation;
            e.cfg = cfg.clone();
            e.current.store(generation.0, Relaxed);
            (e.sink.take(), e.join.take(), e.current.clone())
        };
        self.publish_bindings();
        // 2. Outside the lock: stop + join the old transport.
        if let Some(s) = old_sink {
            s.stop();
        }
        if let Some(j) = old_join {
            let _ = j.join();
        }
        // 3. Create the new sink (NDI create runs on its own thread).
        let (sink, join): SinkParts = match &cfg.kind {
            OutputKind::Pixels(px) => (Arc::new(PixelsSink::new(px.clone())), None),
            OutputKind::Tap => (Arc::new(TapSink::new()), None),
            OutputKind::Ndi { source_name, rate } => {
                let rt = self.ndi_runtime();
                let (name, rate) = (source_name.clone(), *rate);
                let factory: OutFactory = Box::new(move || {
                    let rt = rt?;
                    NdiOut::create(rt, &name, rate).map(|o| Box::new(o) as Box<dyn VideoOut>)
                });
                self.spawn_paced(id, generation, rate, factory, &current)?
            }
            OutputKind::Paced { rate, factory, .. } => {
                let f = factory.clone();
                self.spawn_paced(id, generation, *rate, Box::new(move || f()), &current)?
            }
        };
        // 4. Install unless a newer operation happened meanwhile.
        let stale = {
            let mut map = self.registry.lock();
            match map.get_mut(&id) {
                Some(e) if e.generation == generation => {
                    e.sink = Some(sink.clone());
                    e.join = join;
                    None
                }
                _ => Some(join),
            }
        };
        if let Some(join) = stale {
            sink.stop();
            if let Some(j) = join {
                let _ = j.join();
            }
            return Ok(generation);
        }
        self.publish_bindings();
        Ok(generation)
    }

    fn spawn_paced(&self, id: OutputId, generation: OutputGen, rate: FrameRate, factory: OutFactory, current: &Arc<AtomicU64>) -> Result<SinkParts, OutputError> {
        let cur = current.clone();
        let (sink, join) = paced::spawn(format!("rhema-ndi-{}", id.0), rate, factory, Box::new(move || cur.load(Relaxed) == generation.0))
            .map_err(|e| OutputError::Spawn(e.to_string()))?;
        Ok((sink, Some(join)))
    }

    /// Stop and remove an output. Joins its thread outside the registry lock. Returns the
    /// generation that stopped it.
    pub fn stop(&self, id: OutputId) -> Option<OutputGen> {
        let _turn = self.turn(id);
        let generation = OutputGen(self.next_gen.fetch_add(1, Relaxed));
        let removed = {
            let mut map = self.registry.lock();
            let e = map.remove(&id)?;
            e.current.store(generation.0, Relaxed);
            e
        };
        self.publish_bindings();
        if let Some(s) = &removed.sink {
            s.stop();
        }
        if let Some(j) = removed.join {
            let _ = j.join();
        }
        Some(generation)
    }

    fn publish_bindings(&self) {
        let bindings: Vec<Binding> = {
            let map = self.registry.lock();
            let mut ids: Vec<&OutputId> = map.keys().collect();
            ids.sort();
            ids.into_iter()
                .filter_map(|id| {
                    let e = map.get(id)?;
                    Some(Binding { look: e.cfg.look(), sink: e.sink.clone()?, main: e.cfg.main })
                })
                .collect()
        };
        self.send(Cmd::Bindings(bindings));
    }

    /// Status of every configured output (registry lock released before sinks are read).
    pub fn status(&self) -> Vec<OutputStatus> {
        let entries: Vec<StatusRow> = {
            let map = self.registry.lock();
            map.iter().map(|(id, e)| (*id, e.generation, e.cfg.main, e.sink.clone())).collect()
        };
        let mut out: Vec<OutputStatus> = entries
            .into_iter()
            .map(|(id, generation, main, sink)| match sink {
                Some(s) => OutputStatus { id, generation, state: s.state(), stats: s.snapshot(), main },
                None => OutputStatus { id, generation, state: SinkState::Opening, stats: SinkSnapshot::default(), main },
            })
            .collect();
        out.sort_by_key(|s| s.id);
        out
    }

    /// Whether any output is an audience (OUT-60): a live projector `Pixels` output or a paced
    /// sender (NDI) that is live. Unknown state does not count, and neither does a `Tap`: taps
    /// feed operator monitors, which nobody in the room or downstream sees.
    pub fn has_audience(&self) -> bool {
        let sinks: Vec<Arc<dyn Sink>> = {
            let map = self.registry.lock();
            map.values().filter(|e| !matches!(e.cfg.kind, OutputKind::Tap)).filter_map(|e| e.sink.clone()).collect()
        };
        sinks.iter().any(|s| s.state() == SinkState::Live)
    }

    /// The newest frame of a `Tap` output since the last call (Live monitor / tests).
    pub fn latest_frame(&self, id: OutputId) -> Option<Arc<crate::frame::Frame>> {
        let sink = self.registry.lock().get(&id).and_then(|e| e.sink.clone())?;
        sink_as_tap(&sink).and_then(TapSink::take)
    }

    pub fn compositor(&self) -> CompositorSnapshot {
        let s = &self.stats;
        CompositorSnapshot {
            renders: s.renders.load(Relaxed),
            skipped: s.skipped.load(Relaxed),
            errors: s.errors.load(Relaxed),
            last_render_us: s.last_render_us.load(Relaxed),
            frame_rev: s.frame_rev.load(Relaxed),
            pages_rev: PresentRev(s.pages_rev.load(Relaxed)),
            pages: s.pages.load(Relaxed),
            page: s.page.load(Relaxed),
        }
    }

    /// Commands dropped because the compositor channel was full.
    pub fn dropped_commands(&self) -> u64 {
        self.dropped.load(Relaxed)
    }

    /// Why the NDI runtime could not be loaded, while it still is not. Once the runtime is
    /// loaded (the operator installed NDI and retried) an earlier failure is no longer reported.
    pub fn ndi_error(&self) -> Option<&str> {
        if rhema_ndi::loader::get().is_some() {
            return None;
        }
        self.ndi_error.get().map(String::as_str)
    }

    /// Stop every output and the compositor, joining all threads.
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        let entries: Vec<Entry> = self.registry.lock().drain().map(|(_, e)| e).collect();
        for e in &entries {
            if let Some(s) = &e.sink {
                s.stop();
            }
        }
        for e in entries {
            if let Some(j) = e.join {
                let _ = j.join();
            }
        }
        let _ = self.tx.send(Cmd::Stop);
        if let Some(h) = self.compositor.take() {
            let _ = h.join();
        }
    }
}

impl Drop for OutputService {
    fn drop(&mut self) {
        if self.compositor.is_some() {
            self.shutdown_inner();
        }
    }
}

/// Taps are the only sinks readers pull frames from.
fn sink_as_tap(sink: &Arc<dyn Sink>) -> Option<&TapSink> {
    let any: &dyn std::any::Any = sink.as_any();
    any.downcast_ref::<TapSink>()
}
