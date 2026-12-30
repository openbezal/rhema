//! The compositor (OUT-01..03, ARCH §6): one thread that owns a headless `Stage` per distinct
//! Look, draws only when a Look's scene changes, converts alpha once per Look, and fans the
//! same `Arc<Frame>` out to every sink of that Look.
//!
//! Clear and Black must always reach every output, so pictures without words never depend on
//! the graphics device, themes or text layout: they are filled on the CPU before anything else
//! in a turn, and the [`watchdog`] pushes them itself when this thread is stuck.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use parking_lot::Mutex;
use rhema_core::{ClearMode, Live, LiveContent, OutputId, PresentRev, ProgramState};
use rhema_ndi::AlphaMode;
use rhema_program::theme;
use rhema_program::{KeyedBlack, LookSpec, Pagination, ProgramScene, RuneMeasurer, Stage, Theme};
use rune::Gpu;

use crate::frame::{Frame, FrameRev, LookId};
use crate::video::{Videos, Viewer};

mod films;
mod health;
mod mailbox;
mod picture;
mod watchdog;

pub use health::{Health, Parts, Problem, WordEnds};
pub use mailbox::Fault;
pub use watchdog::Limits;
pub(crate) use mailbox::{Binding, Desired, Mailbox};
use mailbox::Job;

/// Everything that distinguishes one composite from another.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LookKey {
    pub width: u32,
    pub height: u32,
    pub alpha: AlphaMode,
    pub theme: String,
    pub keyed_black: KeyedBlack,
    pub stamp: bool,
}

impl LookKey {
    fn spec(&self) -> LookSpec {
        LookSpec { width: self.width, height: self.height, keyed: self.alpha.is_keyed(), keyed_black: self.keyed_black, stamp: self.stamp }
    }
}

/// What decides how an output splits a long verse (OUT-07).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartLook {
    pub theme: String,
    pub width: u32,
    pub height: u32,
}

/// Compositor counters, readable from any thread.
#[derive(Debug, Default)]
pub struct CompositorStats {
    pub renders: AtomicU64,
    /// Look updates skipped because the scene was unchanged.
    pub skipped: AtomicU64,
    pub errors: AtomicU64,
    pub last_render_us: AtomicU64,
    pub frame_rev: AtomicU64,
    pub(crate) recoveries: AtomicU64,
}

/// Called (from the compositor's threads) after parts, health or frames change.
pub type OnChange = Arc<dyn Fn() + Send + Sync>;

/// What the compositor, its watchdog and the service share.
pub(crate) struct Shared {
    pub mail: Mailbox,
    pub stats: CompositorStats,
    pub safe: Arc<Theme>,
    /// Problem, cut-off outputs and parts; written by the two compositor threads only.
    info: Mutex<(Option<Problem>, Vec<OutputId>, Parts)>,
    /// How each kind of output splits recent verses. What the operator steps through and what is
    /// drawn both come from here, whoever needs it first, so they cannot disagree.
    splits: Mutex<HashMap<SplitKey, Option<Arc<Pagination>>>>,
    on_change: Option<OnChange>,
    /// The videos behind the outputs' themes.
    films: Viewer,
}

impl Shared {
    pub fn new(on_change: Option<OnChange>, videos: &Videos) -> Arc<Shared> {
        Arc::new_cyclic(|me: &Weak<Shared>| Shared {
            films: videos.viewer({
                let me = me.clone();
                move || {
                    if let Some(s) = me.upgrade() {
                        s.mail.tick();
                    }
                }
            }),
            mail: Mailbox::new(builtin_themes()),
            stats: CompositorStats::default(),
            safe: Arc::new(Theme::safe()),
            info: Mutex::new((None, Vec::new(), Parts::default())),
            splits: Mutex::default(),
            on_change,
        })
    }

    pub fn health(&self) -> Health {
        let video = films::problem(self);
        let g = self.info.lock();
        Health { problem: g.0, recoveries: self.stats.recoveries.load(Relaxed), cut_off: g.1.clone(), video }
    }
    /// How `theme` splits what is Live at this size (OUT-07). Measured once per verse, on the
    /// thread that asks first.
    fn split(&self, state: &ProgramState, theme: &Theme, width: u32, height: u32) -> Option<Arc<Pagination>> {
        let rev = state.live.rev;
        let key = SplitKey { rev, theme: theme.id.clone(), theme_rev: theme.rev, width, height };
        if let Some(known) = self.splits.lock().get(&key) {
            return known.clone();
        }
        let split = Pagination::compute(&state.live.content, theme, width, height, &RuneMeasurer).map(Arc::new);
        let mut g = self.splits.lock();
        // A slow picture of an earlier verse may still be on its way.
        g.retain(|k, _| k.rev.0 + 8 > rev.0);
        g.entry(key).or_insert(split).clone()
    }

    fn theme(&self, want: &Desired, id: &str) -> Arc<Theme> {
        want.themes.get(id).cloned().unwrap_or_else(|| self.safe.clone())
    }

    /// How many parts these looks need for what is Live right now, whether or not it has been
    /// drawn yet.
    pub fn count_now(&self, looks: &[(OutputId, PartLook)]) -> Parts {
        self.count(&self.mail.latest(), looks)
    }

    /// Where an output that looks like this splits what is Live right now, in words.
    pub fn word_ends_now(&self, look: &PartLook) -> Option<(PresentRev, WordEnds)> {
        let want = self.mail.latest();
        let theme = self.theme(&want, &look.theme);
        let split = catch_unwind(AssertUnwindSafe(|| self.split(&want.state, &theme, look.width, look.height))).ok().flatten()?;
        let (primary, secondary) = split.word_ends();
        Some((want.state.live.rev, WordEnds { primary, secondary }))
    }

    fn count(&self, want: &Desired, looks: &[(OutputId, PartLook)]) -> Parts {
        let count = |l: &PartLook| {
            let theme = self.theme(want, &l.theme);
            catch_unwind(AssertUnwindSafe(|| self.split(&want.state, &theme, l.width, l.height))).ok().flatten().map_or(1, |p| p.pages())
        };
        let by_output = looks.iter().map(|(id, l)| (*id, count(l).min(usize::from(u16::MAX)) as u16)).collect();
        Parts { rev: want.state.live.rev, by_output }
    }

    pub fn parts(&self) -> Parts {
        self.info.lock().2.clone()
    }
    fn set_problem(&self, p: Option<Problem>) {
        self.info.lock().0 = p;
    }
    fn has_given_up(&self) -> bool {
        self.info.lock().0 == Some(Problem::Stopped)
    }
    fn changed(&self) {
        if let Some(f) = &self.on_change {
            f();
        }
    }

    /// Draw everything again, starting a new thread if drawing had been given up.
    pub fn restart(&self) {
        let want = self.mail.latest();
        for t in want.looks().iter().filter_map(|k| want.themes.get(&k.theme)) {
            if let Some(v) = t.background.video() {
                self.films.retry(v);
            }
        }
        let stopped = self.has_given_up();
        self.set_problem(None);
        self.mail.with(|g| {
            g.dead |= stopped;
            g.force = true;
            g.seq += 1;
        });
    }

    /// Wait for the drawing threads to end, but not for one that is stuck: it may never.
    pub fn wait_stopped(&self, timeout: std::time::Duration) {
        let end = Instant::now() + timeout;
        self.mail.watch(|g| if g.threads == 0 || Instant::now() >= end { mailbox::Watch::Act(()) } else { mailbox::Watch::Wait(Some(end)) });
    }

    /// Finish straight-alpha pixels into a frame for `key`.
    #[allow(clippy::too_many_arguments)]
    fn frame(&self, want: &Desired, key: &LookKey, look: LookId, rev: u64, (page, pages): (u16, u16), mut px: Vec<u8>, started: Instant, only_video: bool) -> Arc<Frame> {
        picture::fade(&mut px, want.fade);
        rhema_ndi::alpha::from_straight_in_place(&mut px, key.alpha);
        let render_us = started.elapsed().as_micros() as u32;
        self.stats.renders.fetch_add(1, Relaxed);
        self.stats.last_render_us.store(render_us as u64, Relaxed);
        self.stats.frame_rev.fetch_max(rev, Relaxed);
        let present_rev = want.state.live.rev;
        Arc::new(Frame {
            look,
            rev: FrameRev(rev),
            present_rev,
            page,
            pages,
            only_video,
            trace: want.trace,
            width: key.width,
            height: key.height,
            alpha: key.alpha,
            pixels: Arc::from(px),
            accepted_at: want.accepted_at,
            ready_at: Instant::now(),
            accepted_epoch_ms: want.epoch_ms,
            render_us,
            metadata: Frame::metadata_xml(look, FrameRev(rev), present_rev, page, pages, want.trace, want.epoch_ms),
        })
    }
}

/// Start a compositor thread for `epoch`.
pub(crate) fn spawn(shared: &Arc<Shared>, epoch: u64) -> std::io::Result<()> {
    shared.mail.with(|g| g.threads += 1);
    let theirs = shared.clone();
    let spawned = std::thread::Builder::new().name("rhema-compositor".into()).spawn(move || {
        let shared = theirs;
        let run = catch_unwind(AssertUnwindSafe(|| Compositor::new(shared.clone(), epoch).run()));
        shared.mail.with(|g| {
            g.dead |= run.is_err() && g.epoch == epoch;
            g.threads -= 1;
        });
    });
    if spawned.is_err() {
        shared.mail.with(|g| g.threads -= 1);
    }
    spawned.map(drop)
}

pub(crate) fn spawn_watchdog(shared: &Arc<Shared>, limits: Limits) -> std::io::Result<std::thread::JoinHandle<()>> {
    let shared = shared.clone();
    std::thread::Builder::new().name("rhema-output-watch".into()).spawn(move || watchdog::run(shared, limits))
}

#[derive(Default)]
struct LookState {
    id: LookId,
    stage: Option<Stage>,
    last: Option<Shown>,
}

/// What a Look's outputs show now.
struct Shown {
    scene: ProgramScene,
    fade: u16,
    frame: Arc<Frame>,
    /// Set when this is not quite what was asked for.
    problem: Option<Problem>,
}

/// What a split depends on: the content, by its revision, and the theme and size.
#[derive(Clone, PartialEq, Eq, Hash)]
struct SplitKey {
    rev: PresentRev,
    theme: String,
    theme_rev: u64,
    width: u32,
    height: u32,
}

/// How long after a picture failed completely to try it again.
const RETRY: std::time::Duration = std::time::Duration::from_secs(1);

struct Compositor {
    shared: Arc<Shared>,
    epoch: u64,
    looks: HashMap<LookKey, LookState>,
    next_look: u32,
    gpu: Option<Arc<Gpu>>,
    /// An output was given its first picture in this turn.
    first_picture: bool,
    /// Health and parts as the desk was last told.
    told: (Health, Parts),
    films: films::Films,
    only_video: bool,
}

/// After a restart nothing is on air: outputs open in Clear (OUT-65).
pub fn initial_state() -> ProgramState {
    ProgramState { live: Live { rev: PresentRev(0), content: LiveContent::Cleared(ClearMode::Transparent), by_operator: true }, on_air: false, black: false }
}

/// Why a draw produced nothing usable.
enum DrawError {
    /// Rune reported an error; the stage is still good.
    Failed,
    /// A crash or a lost graphics device: every stage and the device must go.
    Broken,
    /// This thread has been replaced.
    Replaced,
}

impl Compositor {
    fn new(shared: Arc<Shared>, epoch: u64) -> Self {
        Compositor { shared, epoch, looks: HashMap::new(), next_look: 1, gpu: None, first_picture: false, told: Default::default(), films: films::Films::default(), only_video: false }
    }

    fn run(mut self) {
        let mut seen = (0, 0);
        let mut retry = None;
        while let Some(job) = self.shared.mail.take(self.epoch, seen, retry) {
            seen = (job.seq, job.tick);
            self.only_video = job.only_video;
            let mut turn = catch_unwind(AssertUnwindSafe(|| self.turn(&job)));
            if turn.is_err() {
                // Something outside a draw crashed. Start clean, once.
                self.drop_gpu();
                self.shared.splits.lock().clear();
                let again = Job { want: job.want.clone(), seq: job.seq, force: true, tick: job.tick, only_video: false };
                self.only_video = false;
                turn = catch_unwind(AssertUnwindSafe(|| self.turn(&again)));
            }
            if !self.shared.mail.is_current(self.epoch) {
                return;
            }
            let problem = turn.unwrap_or(Some(Problem::HoldingLastPicture));
            // A verse that could not be drawn is tried again until it can, or something newer is
            // wanted. Looks that did draw are not drawn again.
            retry = (problem == Some(Problem::HoldingLastPicture)).then_some(RETRY);
            self.shared.set_problem(problem);
            if !job.only_video {
                let _ = catch_unwind(AssertUnwindSafe(|| self.check_text(&job)));
            }
            // Told first, so that whoever finds nothing left to draw has also been told.
            let first = std::mem::take(&mut self.first_picture);
            let now = (self.shared.health(), self.shared.parts());
            if first || job.force || self.told != now {
                self.told = now;
                self.shared.changed();
            }
            self.shared.mail.finish(self.epoch, seen.0);
        }
    }

    /// The outputs whose parts are counted: the ones drawn for, and the ones only asked about.
    fn counted(want: &Desired) -> Vec<(OutputId, PartLook)> {
        let look = |l: &LookKey| PartLook { theme: l.theme.clone(), width: l.width, height: l.height };
        want.bindings.iter().map(|b| (b.id, look(&b.look))).chain(want.count.iter().cloned()).collect()
    }

    /// Bring every output up to date with `job`. Returns what the operator must know.
    fn turn(&mut self, job: &Job) -> Option<Problem> {
        let want = &job.want;
        self.looks.retain(|k, _| want.bindings.iter().any(|b| b.look == *k));
        self.films.update(&self.shared, want);
        let mut problem = None;
        let mut todo: Vec<(LookKey, ProgramScene)> = Vec::new();
        let text_free = want.is_text_free();
        // Every output shows the same step; one with fewer parts stays on its last (OUT-08).
        let step = if want.page.0 == want.state.live.rev { want.page.1 } else { 0 };
        for key in want.looks() {
            if !want.themes.contains_key(&key.theme) && !text_free {
                problem = Some(Problem::PlainTheme);
            }
            let theme = self.shared.theme(want, &key.theme);
            let parts = if text_free { None } else { self.shared.split(&want.state, &theme, key.width, key.height) };
            let mut scene = ProgramScene::derive(&want.state, &theme, &key.spec(), parts.as_deref(), step);
            scene.image = self.films.background(&self.shared, want, &scene);
            let next_look = &mut self.next_look;
            let ls = self.looks.entry(key.clone()).or_insert_with(|| {
                let id = LookId(*next_look);
                *next_look += 1;
                LookState { id, ..LookState::default() }
            });
            let unchanged = ls.last.as_ref().filter(|l| !job.force && l.scene == scene && l.fade == want.fade);
            if let Some((frame, p)) = unchanged.map(|l| (l.frame.clone(), l.problem)) {
                self.shared.stats.skipped.fetch_add(1, Relaxed);
                problem = p.or(problem);
                self.publish(want, &key, &frame); // for an output that just joined
                continue;
            }
            match picture::flat_colour(&scene) {
                Some(colour) => {
                    let rev = self.shared.mail.next_rev(self.epoch)?; // (this thread was replaced)
                    self.show(want, &key, scene, rev, picture::fill(key.width, key.height, colour, key.stamp.then_some(rev as u16)), Instant::now(), None);
                }
                None => todo.push((key, scene)),
            }
        }
        for (key, scene) in todo {
            // The words come first: a video can wait for its next picture.
            if self.shared.mail.clear_is_waiting(job.seq) || (job.only_video && !self.shared.mail.is_latest(job.seq)) {
                return problem; // this picture is already out of date; the next turn starts at once
            }
            match self.draw(want, &key, scene) {
                Ok(p) => problem = p.or(problem),
                Err(()) => return None,
            }
        }
        if !job.only_video {
            self.count_parts(want);
        }
        problem
    }

    /// Count each output's parts, for the operator. Last, so that a Clear or Black is out before
    /// anything is measured.
    fn count_parts(&mut self, want: &Desired) {
        let parts = self.shared.count(want, &Self::counted(want));
        self.shared.info.lock().2 = parts;
    }

    /// Draw one Look on the graphics device, falling back step by step (OUT-17, ARCH-23): a
    /// fresh device after a crash or loss, then a plain theme, then a fresh device again.
    /// `Err` = this thread has been replaced.
    fn draw(&mut self, want: &Desired, key: &LookKey, scene: ProgramScene) -> Result<Option<Problem>, ()> {
        let started = Instant::now();
        let mut plain = scene.clone();
        plain.theme = self.shared.safe.clone();
        plain.image = None;
        let mut rebuilt = false;
        let mut plan = vec![(&plain, Some(Problem::PlainTheme)), (&scene, None)];
        while let Some((picture, problem)) = plan.pop() {
            let Some(rev) = self.shared.mail.next_rev(self.epoch) else { return Err(()) };
            let mut drawn = picture.clone();
            drawn.stamp = key.stamp.then_some(rev as u16);
            match self.try_draw(key, drawn) {
                Ok(px) => {
                    self.show(want, key, scene, rev, px, started, problem);
                    return Ok(problem);
                }
                Err(DrawError::Replaced) => return Err(()),
                Err(e) => {
                    self.shared.stats.errors.fetch_add(1, Relaxed);
                    if matches!(e, DrawError::Broken) || plan.is_empty() {
                        self.drop_gpu();
                        if !rebuilt {
                            rebuilt = true;
                            self.shared.stats.recoveries.fetch_add(1, Relaxed);
                            plan.push((picture, problem));
                        }
                    }
                }
            }
        }
        if scene.text.is_none() {
            // A Clear that shows the theme background: its nearest colour, never the old words.
            let Some(rev) = self.shared.mail.next_rev(self.epoch) else { return Err(()) };
            let px = picture::fill(key.width, key.height, picture::nearest_colour(&scene), key.stamp.then_some(rev as u16));
            self.show(want, key, scene, rev, px, started, Some(Problem::PlainTheme));
            return Ok(Some(Problem::PlainTheme));
        }
        Ok(Some(Problem::HoldingLastPicture))
    }

    fn try_draw(&mut self, key: &LookKey, scene: ProgramScene) -> Result<Vec<u8>, DrawError> {
        let fault = self.shared.mail.pop_fault();
        if let Some(Fault::Stall(d)) = fault {
            std::thread::sleep(d);
            if !self.shared.mail.is_current(self.epoch) {
                return Err(DrawError::Replaced);
            }
        }
        if fault == Some(Fault::Error) {
            return Err(DrawError::Failed);
        }
        let Some(ls) = self.looks.get_mut(key) else { return Err(DrawError::Failed) };
        let gpu = &mut self.gpu;
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            let stage = match &mut ls.stage {
                Some(s) => s,
                none => none.insert(Stage::new(key.width, key.height, gpu.clone())?),
            };
            let device = gpu.get_or_insert_with(|| stage.gpu());
            match fault {
                Some(Fault::Panic) => panic!("injected failure"),
                Some(Fault::LoseGpu) => device.device.destroy(),
                _ => {}
            }
            let frame = stage.render(Arc::new(scene));
            // A lost device can still hand back a (blank) picture: never show it.
            if device.device.is_lost() { Ok(None) } else { frame.map(Some) }
        }));
        match drawn {
            Ok(Ok(Some(f))) if (f.width, f.height) == (key.width, key.height) => Ok(f.bytes),
            Ok(Ok(Some(_))) => Err(DrawError::Failed),
            Ok(Ok(None)) | Err(_) => Err(DrawError::Broken),
            // A stage that cannot even be built, or a device that is gone.
            Ok(Err::<_, String>(_)) if self.gpu.as_ref().is_none_or(|g| g.device.is_lost()) => Err(DrawError::Broken),
            Ok(Err(_)) => Err(DrawError::Failed),
        }
    }

    /// Let go of every stage and the device. They may be broken, so even this is guarded.
    fn drop_gpu(&mut self) {
        for ls in self.looks.values_mut() {
            let stage = ls.stage.take();
            let _ = catch_unwind(AssertUnwindSafe(|| drop(stage)));
        }
        let gpu = self.gpu.take();
        let _ = catch_unwind(AssertUnwindSafe(|| drop(gpu)));
    }

    #[allow(clippy::too_many_arguments)]
    fn show(&mut self, want: &Desired, key: &LookKey, scene: ProgramScene, rev: u64, px: Vec<u8>, started: Instant, problem: Option<Problem>) {
        let Some(id) = self.looks.get(key).map(|l| l.id) else { return };
        let pages = scene.text.as_ref().map_or((0, 1), |t| (t.page as u16, t.pages as u16));
        let frame = self.shared.frame(want, key, id, rev, pages, px, started, self.only_video);
        self.publish(want, key, &frame);
        if let Some(ls) = self.looks.get_mut(key) {
            ls.last = Some(Shown { scene, fade: want.fade, frame, problem });
        }
    }

    fn publish(&mut self, want: &Desired, key: &LookKey, frame: &Arc<Frame>) {
        if self.shared.mail.is_current(self.epoch) {
            for b in want.bindings.iter().filter(|b| b.look == *key) {
                self.first_picture |= b.sink.snapshot().last_rev.is_none();
                b.sink.submit(frame.clone());
            }
        }
    }

    /// Find the outputs that cannot show every word. After the pictures are out, and only when
    /// nothing newer is waiting.
    fn check_text(&mut self, job: &Job) {
        if !self.shared.mail.is_latest(job.seq) {
            return;
        }
        let mut cut: Vec<OutputId> = Vec::new();
        for (id, l) in Self::counted(&job.want) {
            let theme = self.shared.theme(&job.want, &l.theme);
            if self.shared.split(&job.want.state, &theme, l.width, l.height).is_some_and(|p| p.cuts_text(&theme, l.width, l.height, &RuneMeasurer)) {
                cut.push(id);
            }
        }
        self.shared.info.lock().1 = cut;
    }
}

/// Default themes known to a new compositor.
pub fn builtin_themes() -> Vec<Arc<Theme>> {
    let mut v: Vec<Arc<Theme>> = Theme::builtins().into_iter().map(Arc::new).collect();
    v.push(Arc::new(Theme::safe()));
    v
}

/// Theme id used when an output names none.
pub const DEFAULT_THEME: &str = theme::CLASSIC_DARK;
