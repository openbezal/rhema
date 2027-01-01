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
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};
use rhema_core::{Desk, OutputId, PresentRev, ProgramState};
use rhema_ndi::{FrameRate, LoadOptions, NdiRuntime};
use rhema_program::{KeyedBlack, Theme};

use crate::compositor::{self, Binding, Fault, Health, Limits, OnChange, PartLook, Parts, Shared, WordEnds, builtin_themes};
use crate::ndi_out::NdiOut;
use crate::paced::{self, OutFactory, VideoOut};
use crate::pixels_sink::{PixelsSink, TapSink};
use crate::sink::{Sink, SinkSnapshot, SinkState};
use crate::video::Videos;

mod config;
pub use config::{CompositorSnapshot, OutputConfig, OutputError, OutputGen, OutputKind, OutputStatus, PacedFactory, Uses};

struct Entry {
    generation: OutputGen,
    cfg: OutputConfig,
    /// Shared with the sender thread for late-creation discard.
    current: Arc<AtomicU64>,
    sink: Option<Arc<dyn Sink>>,
    join: Option<JoinHandle<()>>,
    /// Why it could not be started.
    error: Option<String>,
}

/// A started sink and the thread to join when it stops (none for in-place sinks).
type SinkParts = (Arc<dyn Sink>, Option<JoinHandle<()>>);

/// A registry row copied out for status, so sinks are read after the lock is released.
type StatusRow = (OutputId, OutputGen, Option<Arc<dyn Sink>>, Option<String>);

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
#[derive(Clone, Default)]
pub struct ServiceOptions {
    /// How to find the NDI runtime when the first NDI output starts.
    pub ndi: LoadOptions,
    pub limits: Limits,
    /// Called from the service's threads when pages or health change. Must not block.
    pub on_change: Option<OnChange>,
    /// Shared between services, so that what they show is at the same moment.
    pub videos: Videos,
    /// Show every change at once, whatever the themes say: for the operator's Preview.
    pub cuts_only: bool,
}

/// The files themes draw with, by asset id.
#[derive(Clone, Default)]
pub struct ThemeAssets {
    /// Images, and the first picture of each video.
    pub images: Vec<(String, rune::Pixels)>,
    pub videos: Vec<(String, PathBuf)>,
}

/// The output service. Dropping it stops everything.
pub struct OutputService {
    shared: Arc<Shared>,
    registry: Mutex<HashMap<OutputId, Entry>>,
    /// Outputs with a configure/stop in flight, and the wake-up for callers waiting their turn.
    busy: Mutex<HashSet<OutputId>>,
    busy_cv: Condvar,
    /// Held from reading the registry to handing the list over, so an older list of outputs
    /// never replaces a newer one. No sink is touched while it is held.
    publishing: Mutex<()>,
    next_gen: AtomicU64,
    next_trace: AtomicU64,
    watchdog: Option<JoinHandle<()>>,
    ndi_opts: LoadOptions,
    ndi_error: Mutex<Option<String>>,
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl OutputService {
    /// Start the compositor thread and its watchdog.
    pub fn start(opts: ServiceOptions) -> Result<OutputService, OutputError> {
        let shared = Shared::new(opts.on_change, &opts.videos, opts.cuts_only);
        let spawned = |e: std::io::Error| OutputError::Spawn(e.to_string());
        compositor::spawn(&shared, 0).map_err(spawned)?;
        let watchdog = compositor::spawn_watchdog(&shared, opts.limits).map_err(spawned)?;
        Ok(OutputService {
            shared,
            registry: Mutex::new(HashMap::new()),
            busy: Mutex::new(HashSet::new()),
            busy_cv: Condvar::new(),
            publishing: Mutex::new(()),
            next_gen: AtomicU64::new(1),
            next_trace: AtomicU64::new(1),
            watchdog: Some(watchdog),
            ndi_opts: opts.ndi,
            ndi_error: Mutex::new(None),
        })
    }

    /// Hand the compositor a new program snapshot (from `Effect::Render`). Returns its trace id.
    pub fn submit(&self, state: Arc<ProgramState>) -> u64 {
        self.submit_at(state, 0)
    }

    /// Like [`submit`](Self::submit), beginning with part `part` of a long verse (OUT-08).
    pub fn submit_at(&self, state: Arc<ProgramState>, part: usize) -> u64 {
        let trace = self.next_trace.fetch_add(1, Relaxed);
        self.push_state(state, trace, Some(part).filter(|p| *p > 0));
        trace
    }

    /// Like [`submit`](Self::submit) with a caller-chosen trace id (from the `[LAT]` chain).
    pub fn submit_traced(&self, state: Arc<ProgramState>, trace: u64) {
        self.push_state(state, trace, None);
    }

    fn push_state(&self, state: Arc<ProgramState>, trace: u64, part: Option<usize>) {
        self.shared.mail.change(|w| {
            if let Some(p) = part {
                w.page = (state.verse().rev, p);
            }
            w.state = state;
            w.trace = trace;
            w.accepted_at = Instant::now();
            w.epoch_ms = epoch_ms();
        });
    }

    /// Show step `page` of the Live content at `rev` on every output; one with fewer parts stays
    /// on its last (OUT-08). Ignored once Live moves on.
    pub fn set_page(&self, rev: PresentRev, page: usize) {
        self.shared.mail.change(|w| {
            if rev >= w.state.verse().rev {
                w.page = (rev, page);
            }
        });
    }

    /// Master program opacity, in thousandths. Clear and Black are never affected.
    pub fn set_fade(&self, thousandths: u16) {
        self.shared.mail.change(|w| w.fade = thousandths.min(1000));
    }

    /// Also count parts for these outputs, without drawing them. The Preview monitor uses this
    /// to say how many parts a staged verse will have on the outputs that are running.
    pub fn count_parts_for(&self, looks: Vec<(OutputId, PartLook)>) {
        self.shared.mail.change(|w| w.count = looks);
    }

    /// How many parts outputs that look like this need for what was last submitted (OUT-08). The
    /// answer is the one they are drawn with, also when nothing has been drawn yet.
    pub fn count_now(&self, looks: &[(OutputId, PartLook)]) -> Parts {
        self.shared.count_now(looks)
    }

    /// Where an output that looks like this splits what was last submitted, in words.
    pub fn word_ends_now(&self, look: &PartLook) -> Option<(PresentRev, WordEnds)> {
        self.shared.word_ends_now(look)
    }

    /// How many parts each output needed for what was last drawn.
    pub fn parts(&self) -> Parts {
        self.shared.parts()
    }

    /// Replace the theme set (saved themes only — drafts never reach outputs, OUT-80). Built-in
    /// and safe themes are always available.
    pub fn set_themes(&self, themes: impl IntoIterator<Item = Theme>) {
        self.change_themes(themes, ThemeAssets::default(), None);
    }

    /// Replace the theme set, add the files they draw with, and give outputs using the
    /// first theme of `moved` the second one. All of it is one change, so an output is drawn
    /// once at most and never with a theme that is half gone.
    pub fn change_themes(&self, themes: impl IntoIterator<Item = Theme>, assets: ThemeAssets, moved: Option<(&str, &str)>) {
        let mut all = builtin_themes();
        for t in themes {
            all.retain(|b| b.id != t.id);
            all.push(Arc::new(t.sanitized()));
        }
        let all: HashMap<String, Arc<Theme>> = all.into_iter().map(|t| (t.id.clone(), t)).collect();
        let _turn = self.publishing.lock();
        if let Some((from, to)) = moved {
            for e in self.registry.lock().values_mut().filter(|e| e.cfg.theme == from) {
                e.cfg.theme = to.into();
            }
            for e in self.registry.lock().values_mut().filter(|e| e.cfg.uses.song_theme.as_deref() == Some(from)) {
                e.cfg.uses.song_theme = Some(to.into());
            }
        }
        let bindings = self.bindings();
        self.shared.mail.change(|w| {
            w.themes = Arc::new(all);
            w.bindings = bindings;
            Arc::make_mut(&mut w.images).extend(assets.images);
            Arc::make_mut(&mut w.videos).extend(assets.videos);
        });
    }

    /// Whether the operator can see the monitors. While not, no video is decoded only for them.
    pub fn set_watched(&self, yes: bool) {
        self.shared.mail.change(|w| w.watched = yes);
    }

    /// Register a decoded background image by asset id.
    pub fn set_image(&self, asset: impl Into<String>, pixels: rune::Pixels) {
        self.shared.mail.change(|w| {
            Arc::make_mut(&mut w.images).insert(asset.into(), pixels);
        });
    }

    fn validate(map: &HashMap<OutputId, Entry>, id: OutputId, cfg: &OutputConfig) -> Result<(), OutputError> {
        // A projector may be sharper than the largest NDI picture.
        let max = if matches!(cfg.kind, OutputKind::Projector { .. }) { (7680, 4320) } else { (3840, 2160) };
        if cfg.width == 0 || cfg.height == 0 || cfg.width > max.0 || cfg.height > max.1 {
            return Err(OutputError::BadResolution(cfg.width, cfg.height));
        }
        if let Some((ndi, name)) = cfg.feed_name() {
            if name.trim().is_empty() {
                return Err(OutputError::EmptyName);
            }
            // Every registered output counts, including one whose sender is still being
            // created: the name is reserved from the moment its configure is accepted.
            let taken = map.iter().any(|(oid, e)| *oid != id && e.cfg.feed_name().is_some_and(|(p, n)| p == ndi && n.eq_ignore_ascii_case(name)));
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
            *self.ndi_error.lock() = Some(msg.clone());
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
            let e = map.entry(id).or_insert_with(|| Entry { generation, cfg: cfg.clone(), current: Arc::new(AtomicU64::new(generation.0)), sink: None, join: None, error: None });
            e.generation = generation;
            e.cfg = cfg.clone();
            e.error = None;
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
        let started: Result<SinkParts, OutputError> = match &cfg.kind {
            OutputKind::Projector { pixels, on_display } => Ok((Arc::new(PixelsSink::new(pixels.clone(), Some(on_display.clone()))), None)),
            OutputKind::Monitor(px) => Ok((Arc::new(PixelsSink::new(px.clone(), None)), None)),
            OutputKind::Tap => Ok((Arc::new(TapSink::new()), None)),
            OutputKind::Ndi { source_name, rate } => {
                let rt = self.ndi_runtime();
                let (name, rate) = (source_name.clone(), *rate);
                let factory: OutFactory = Box::new(move || {
                    let rt = rt?;
                    NdiOut::create(rt, &name, rate).map(|o| Box::new(o) as Box<dyn VideoOut>)
                });
                self.spawn_paced(id, generation, rate, factory, &current)
            }
            OutputKind::Paced { rate, factory, .. } => {
                let f = factory.clone();
                self.spawn_paced(id, generation, *rate, Box::new(move || f()), &current)
            }
        };
        let (sink, join) = match started {
            Ok(parts) => parts,
            Err(e) => {
                // It stays in the list as failed, not as "opening" for ever.
                if let Some(entry) = self.registry.lock().get_mut(&id)
                    && entry.generation == generation
                {
                    entry.error = Some(e.to_string());
                }
                return Err(e);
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

    /// Change how an output looks while it keeps running: the transport is not touched, so an
    /// NDI source or projector window never disappears for a theme change (OUT-62).
    pub fn restyle(&self, id: OutputId, theme: &str, uses: Uses, keyed_black: KeyedBlack) -> Result<(), OutputError> {
        let _turn = self.turn(id);
        {
            let mut map = self.registry.lock();
            let e = map.get_mut(&id).ok_or(OutputError::Unknown)?;
            e.cfg.theme = theme.into();
            e.cfg.uses = uses;
            e.cfg.keyed_black = keyed_black;
        }
        self.publish_bindings();
        Ok(())
    }

    fn spawn_paced(&self, id: OutputId, generation: OutputGen, rate: FrameRate, factory: OutFactory, current: &Arc<AtomicU64>) -> Result<SinkParts, OutputError> {
        let (cur, shared) = (current.clone(), self.shared.clone());
        // The compositor looks again at how fast its videos have to move.
        let turned = Box::new(move || shared.mail.tick());
        let (sink, join) = paced::spawn(format!("rhema-ndi-{}", id.0), rate, factory, Box::new(move || cur.load(Relaxed) == generation.0), turned)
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
        let _turn = self.publishing.lock();
        let bindings = self.bindings();
        self.shared.mail.change(|w| w.bindings = bindings);
    }

    /// The outputs to draw for. Call it holding `publishing`.
    fn bindings(&self) -> Vec<Binding> {
        let map = self.registry.lock();
        let mut ids: Vec<&OutputId> = map.keys().collect();
        ids.sort();
        ids.into_iter()
            .filter_map(|id| {
                let e = map.get(id)?;
                Some(Binding::new(*id, [e.cfg.look(Desk::Bible), e.cfg.look(Desk::Songs)], e.sink.clone()?))
            })
            .collect()
    }

    /// Status of every configured output (registry lock released before sinks are read).
    pub fn status(&self) -> Vec<OutputStatus> {
        let entries: Vec<StatusRow> = {
            let map = self.registry.lock();
            map.iter().map(|(id, e)| (*id, e.generation, e.sink.clone(), e.error.clone())).collect()
        };
        let mut out: Vec<OutputStatus> = entries
            .into_iter()
            .map(|(id, generation, sink, error)| {
                let (state, stats) = match (sink, error) {
                    (_, Some(e)) => (SinkState::Error(e.clone()), SinkSnapshot { last_error: Some(e), ..SinkSnapshot::default() }),
                    (Some(s), None) => (s.state(), s.snapshot()),
                    (None, None) => (SinkState::Opening, SinkSnapshot::default()),
                };
                OutputStatus { id, generation, state, stats }
            })
            .collect();
        out.sort_by_key(|s| s.id);
        out
    }

    /// Whether any output is an audience (OUT-60): a projector whose window is on a display, or
    /// a live paced sender (NDI). Unknown state does not count, and neither do monitors and
    /// taps: only the operator sees those.
    pub fn has_audience(&self) -> bool {
        let sinks: Vec<Arc<dyn Sink>> = {
            let map = self.registry.lock();
            map.values().filter(|e| !matches!(e.cfg.kind, OutputKind::Tap | OutputKind::Monitor(_))).filter_map(|e| e.sink.clone()).collect()
        };
        sinks.iter().any(|s| s.state() == SinkState::Live)
    }

    /// The newest frame of a `Tap` output since the last call (Live monitor / tests).
    pub fn latest_frame(&self, id: OutputId) -> Option<Arc<crate::frame::Frame>> {
        let sink = self.registry.lock().get(&id).and_then(|e| e.sink.clone())?;
        sink_as_tap(&sink).and_then(TapSink::take)
    }

    pub fn compositor(&self) -> CompositorSnapshot {
        let s = &self.shared.stats;
        CompositorSnapshot {
            renders: s.renders.load(Relaxed),
            skipped: s.skipped.load(Relaxed),
            errors: s.errors.load(Relaxed),
            last_render_us: s.last_render_us.load(Relaxed),
            frame_rev: s.frame_rev.load(Relaxed),
        }
    }

    /// How drawing is going, and which outputs cannot show all the words.
    pub fn health(&self) -> Health {
        self.shared.health()
    }

    /// Draw everything again, and start drawing again if it had stopped ("Try again").
    pub fn redraw(&self) {
        self.shared.restart();
    }

    /// Wait until everything asked for so far has been drawn and handed to the outputs.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        self.shared.mail.wait_idle(timeout)
    }

    /// Make the next draws fail, for tests of the safety paths.
    #[doc(hidden)]
    pub fn inject(&self, fault: Fault) {
        self.shared.mail.inject(fault);
    }

    /// Why the NDI runtime could not be loaded, while it still is not. Once the runtime is
    /// loaded (the operator installed NDI and retried) an earlier failure is no longer reported.
    pub fn ndi_error(&self) -> Option<String> {
        if rhema_ndi::loader::get().is_some() {
            return None;
        }
        self.ndi_error.lock().clone()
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
        self.shared.mail.with(|g| g.stop = true);
        if let Some(h) = self.watchdog.take() {
            let _ = h.join();
        }
        self.shared.wait_stopped(Duration::from_secs(2));
    }
}

impl Drop for OutputService {
    fn drop(&mut self) {
        if self.watchdog.is_some() {
            self.shutdown_inner();
        }
    }
}

/// Taps are the only sinks readers pull frames from.
fn sink_as_tap(sink: &Arc<dyn Sink>) -> Option<&TapSink> {
    let any: &dyn std::any::Any = sink.as_any();
    any.downcast_ref::<TapSink>()
}
