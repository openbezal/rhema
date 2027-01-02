//! The compositor (OUT-01..03, ARCH §6): one thread that owns a headless `Stage` per picture
//! size, draws only when a Look's scene changes, converts alpha once per Look, and fans the
//! same `Arc<Frame>` out to every sink of that Look.
//!
//! Clear and Black must always reach every output, so pictures without words never depend on
//! the graphics device, themes or text layout: they are filled on the CPU before anything else
//! in a turn, and the [`watchdog`] pushes them itself when this thread is stuck.

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rhema_core::{ClearMode, Live, LiveContent, OutputId, PresentRev, ProgramState};
use rhema_ndi::AlphaMode;
use rhema_program::theme;
use rhema_program::{KeyedBlack, LookSpec, Pagination, ProgramScene, RuneMeasurer, Stage, Theme};
use rune::Gpu;

use crate::frame::{Frame, FrameRev, LookId, Motion};
use crate::service::Uses;
use crate::video::{FULL_RATE, Videos, Viewer};

mod fade;
mod films;
mod health;
mod mailbox;
mod picture;
mod watchdog;

pub use health::{Health, Parts, Problem, WordEnds};
pub use mailbox::Fault;
pub use watchdog::Limits;
pub(crate) use mailbox::{Binding, Desired, Mailbox};
use fade::Fade;
use mailbox::Job;

/// Everything that distinguishes one composite from another.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LookKey {
    pub width: u32,
    pub height: u32,
    pub alpha: AlphaMode,
    pub theme: String,
    /// The words of what is Live are for this output.
    pub shown: bool,
    /// The theme for verses and the settings this comes from. Outputs share pictures only when
    /// all of it is the same: else, going from a verse to a song, one would take over a picture
    /// another had, older than its own, and fade from words it never showed.
    pub of: (String, Uses),
    pub keyed_black: KeyedBlack,
    pub stamp: bool,
}

impl LookKey {
    /// What this output shows of `state`: the newest it is for, or no words (OUT-68).
    fn state<'a>(&self, state: &'a ProgramState) -> Cow<'a, ProgramState> {
        let live = self.live(state);
        if self.shown || live.is_cleared() {
            return if live == &state.live { Cow::Borrowed(state) } else { Cow::Owned(ProgramState { live: live.clone(), ..state.clone() }) };
        }
        let live = Live { content: LiveContent::Cleared(ClearMode::Transparent), ..state.live.clone() };
        Cow::Owned(ProgramState { live, ..state.clone() })
    }
    fn live<'a>(&self, state: &'a ProgramState) -> &'a Live {
        self.of.1.live(state)
    }
    fn spec(&self) -> LookSpec {
        LookSpec { width: self.width, height: self.height, keyed: self.alpha.is_keyed(), keyed_black: self.keyed_black, stamp: self.stamp }
    }
}

/// What decides how an output splits a long verse (OUT-07).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartLook {
    pub theme: String,
    pub uses: Uses,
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
    /// Never fade.
    cuts_only: bool,
}

impl Shared {
    pub fn new(on_change: Option<OnChange>, videos: &Videos, cuts_only: bool) -> Arc<Shared> {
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
            cuts_only,
        })
    }

    pub fn health(&self) -> Health {
        let video = films::problem(self);
        let g = self.info.lock();
        Health { problem: g.0, recoveries: self.stats.recoveries.load(Relaxed), cut_off: g.1.clone(), video }
    }
    /// How `theme` splits what is Live at this size (OUT-07). Measured once per verse, on the
    /// thread that asks first.
    fn split(&self, live: &Live, theme: &Theme, width: u32, height: u32) -> Option<Arc<Pagination>> {
        let rev = live.rev;
        let key = SplitKey { rev, theme: theme.id.clone(), theme_rev: theme.rev, width, height };
        if let Some(known) = self.splits.lock().get(&key) {
            return known.clone();
        }
        let split = Pagination::compute(&live.content, theme, width, height, &RuneMeasurer).map(Arc::new);
        let mut g = self.splits.lock();
        // A slow picture of an earlier verse may still be on its way.
        g.retain(|k, _| k.rev.0 + 8 > rev.0);
        g.entry(key).or_insert(split).clone()
    }

    /// The theme of an output that looks like this, and how it splits what is Live. `None` if it
    /// is not shown there.
    fn split_for(&self, want: &Desired, l: &PartLook) -> Option<(Arc<Theme>, Arc<Pagination>)> {
        let (theme, shown) = l.uses.pick(&l.theme, l.uses.desk(&want.state));
        let theme = self.theme(want, theme);
        let split = if shown { self.split(l.uses.live(&want.state), &theme, l.width, l.height) } else { None };
        split.map(|s| (theme, s))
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
        let split = catch_unwind(AssertUnwindSafe(|| self.split_for(&want, look))).ok().flatten()?.1;
        let (primary, secondary) = split.word_ends();
        Some((want.state.verse().rev, WordEnds { primary, secondary }))
    }

    fn count(&self, want: &Desired, looks: &[(OutputId, PartLook)]) -> Parts {
        let count = |l: &PartLook| catch_unwind(AssertUnwindSafe(|| self.split_for(want, l))).ok().flatten().map_or(1, |p| p.1.pages());
        let by_output = looks.iter().map(|(id, l)| (*id, count(l).min(usize::from(u16::MAX)) as u16)).collect();
        Parts { rev: want.state.verse().rev, by_output }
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
    pub fn wait_stopped(&self, timeout: Duration) {
        let end = Instant::now() + timeout;
        self.mail.watch(|g| if g.threads == 0 || Instant::now() >= end { mailbox::Watch::Act(()) } else { mailbox::Watch::Wait(Some(end)) });
    }

    /// A frame of finished pixels for `key`.
    #[allow(clippy::too_many_arguments)]
    fn frame(&self, want: &Desired, key: &LookKey, look: LookId, rev: u64, (page, pages): (u16, u16), pixels: Arc<[u8]>, started: Instant, motion: Motion) -> Arc<Frame> {
        let render_us = started.elapsed().as_micros() as u32;
        self.stats.renders.fetch_add(1, Relaxed);
        self.stats.last_render_us.store(render_us as u64, Relaxed);
        self.stats.frame_rev.fetch_max(rev, Relaxed);
        let present_rev = key.live(&want.state).rev;
        Arc::new(Frame {
            look,
            rev: FrameRev(rev),
            present_rev,
            page,
            pages,
            motion,
            trace: want.trace,
            width: key.width,
            height: key.height,
            alpha: key.alpha,
            pixels,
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
    last: Option<Shown>,
    /// The outputs it is drawn for.
    outputs: Vec<OutputId>,
    /// How often they can show a step of a fade.
    gap: Duration,
}

/// What a Look's outputs show now.
struct Shown {
    scene: ProgramScene,
    /// Master opacity.
    opacity: u16,
    frame: Arc<Frame>,
    /// Set when this is not quite what was asked for.
    problem: Option<Problem>,
    /// On the way to `scene`.
    fade: Option<Fade>,
    /// The watchdog has sent something else since.
    overtaken: bool,
}

/// Something that may need the graphics device.
enum Todo {
    /// A new picture.
    Draw,
    /// The next one of a fade.
    Step,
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
const RETRY: Duration = Duration::from_secs(1);
/// How long nothing must change before the stages go. Making one again adds about 5 ms to the
/// next picture, and keeping it costs 30 MB.
const REST: Duration = Duration::from_secs(5);

struct Compositor {
    shared: Arc<Shared>,
    epoch: u64,
    looks: HashMap<LookKey, LookState>,
    next_look: u32,
    /// What Looks are drawn on, by size. Each costs four pictures' worth of memory, and every
    /// draw replaces all there was, so Looks of one size share it.
    stages: HashMap<(u32, u32), Stage>,
    gpu: Option<Arc<Gpu>>,
    /// An output was given its first picture in this turn.
    first_picture: bool,
    /// Health and parts as the desk was last told.
    told: (Health, Parts),
    films: films::Films,
    /// This turn is for a video or a fade only.
    only_moving: bool,
    /// When this turn's change was asked for. `None` = no fade may start in this turn.
    pressed: Option<Instant>,
    /// Pictures the watchdog had sent when last looked.
    pushes: u64,
}

/// After a restart nothing is on air: outputs open in Clear (OUT-65).
pub fn initial_state() -> ProgramState {
    ProgramState { live: Live { rev: PresentRev(0), content: LiveContent::Cleared(ClearMode::Transparent), by_operator: true }, on_air: false, black: false, desk: rhema_core::Desk::Bible, other: None }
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
        Compositor { shared, epoch, looks: HashMap::new(), next_look: 1, stages: HashMap::new(), gpu: None, first_picture: false, told: Default::default(), films: films::Films::default(), only_moving: false, pressed: None, pushes: 0 }
    }

    fn run(mut self) {
        let mut seen = (0, 0);
        let (mut retry, mut step) = (None, None);
        while let Some(job) = self.shared.mail.take(self.epoch, seen, retry, step) {
            seen = (job.seq, job.tick);
            let mut turn = catch_unwind(AssertUnwindSafe(|| self.turn(&job)));
            if turn.is_err() {
                // Something outside a draw crashed. Start clean, once.
                self.drop_gpu();
                self.shared.splits.lock().clear();
                let again = Job { want: job.want.clone(), seq: job.seq, force: true, tick: job.tick, only_moving: false, pressed: None };
                turn = catch_unwind(AssertUnwindSafe(|| self.turn(&again)));
            }
            if !self.shared.mail.is_current(self.epoch) {
                return;
            }
            let problem = turn.unwrap_or(Some(Problem::HoldingLastPicture));
            // A verse that could not be drawn is tried again until it can, or something newer is
            // wanted. Looks that did draw are not drawn again.
            let again = Instant::now() + RETRY;
            retry = (problem == Some(Problem::HoldingLastPicture)).then(|| retry.filter(|_| job.only_moving).unwrap_or(again));
            self.shared.set_problem(problem);
            if !job.only_moving {
                let _ = catch_unwind(AssertUnwindSafe(|| self.check_text(&job)));
            }
            // Told first, so that whoever finds nothing left to draw has also been told.
            let first = std::mem::take(&mut self.first_picture);
            let now = (self.shared.health(), self.shared.parts());
            if first || job.force || self.told != now {
                self.told = now;
                self.shared.changed();
            }
            let fades = || self.looks.values().filter_map(|l| l.last.as_ref()?.fade.as_ref());
            step = fades().map(|f| f.next).min();
            self.shared.mail.finish(self.epoch, seen.0, fades().map(Fade::ends).max(), self.gpu.is_some());
            if retry.is_none() && step.is_none() && self.shared.mail.stays_quiet(self.epoch, seen, REST) {
                self.rest();
            }
        }
    }

    /// The outputs whose parts are counted: the ones drawn for, and the ones only asked about.
    fn counted(want: &Desired) -> Vec<(OutputId, PartLook)> {
        let uses = |shown| Uses { bible: shown, songs: shown, song_theme: None };
        let look = |l: &LookKey| PartLook { theme: l.theme.clone(), uses: uses(l.shown), width: l.width, height: l.height };
        want.bindings.iter().map(|b| (b.id, look(&b.look))).chain(want.count.iter().cloned()).collect()
    }

    /// A revision for a picture about to be made.
    fn next_rev(&mut self) -> Option<u64> {
        let (rev, pushes) = self.shared.mail.next_rev(self.epoch)?;
        if pushes != self.pushes {
            // Outputs may show a Clear or Black that did not come from here. Fading from what
            // was here before it would bring the old words back.
            self.pushes = pushes;
            self.overtaken();
        }
        Some(rev)
    }

    fn overtaken(&mut self) {
        for l in self.looks.values_mut().filter_map(|l| l.last.as_mut()) {
            l.overtaken = true;
            l.fade = None;
        }
    }

    /// An output that joins a Look may have shown something newer than the picture this Look has,
    /// and takes nothing older: the same picture then goes out again as a new one.
    fn renew(&mut self, want: &Desired, key: &LookKey, frame: Arc<Frame>) -> Option<Arc<Frame>> {
        let newer = |b: &Binding| b.look == *key && b.sink.snapshot().last_rev.is_some_and(|r| r > frame.rev.0);
        if !want.bindings.iter().any(newer) {
            return Some(frame);
        }
        let rev = FrameRev(self.next_rev()?);
        let metadata = Frame::metadata_xml(frame.look, rev, frame.present_rev, frame.page, frame.pages, frame.trace, frame.accepted_epoch_ms);
        let new = Arc::new(Frame { rev, metadata, ..(*frame).clone() });
        if let Some(l) = self.looks.get_mut(key).and_then(|l| l.last.as_mut()) {
            l.frame = new.clone();
        }
        Some(new)
    }

    /// Make a place for each new Look. When outputs only change theme, theirs starts with what
    /// they show now, so that a new theme can fade in (OUT-55).
    fn open_looks(&mut self, want: &Desired) {
        let (mut new, mut known) = (Vec::new(), Vec::new());
        for key in want.looks() {
            let theirs: Vec<&Binding> = want.bindings.iter().filter(|b| b.look == key).collect();
            let outputs: Vec<OutputId> = theirs.iter().map(|b| b.id).collect();
            let gap = theirs.iter().map(|b| b.sink.gap()).min().unwrap_or(FULL_RATE);
            if self.looks.contains_key(&key) {
                known.push((key, outputs, gap));
                continue;
            }
            let was = |k: &LookKey, l: &LookState| (k.width, k.height, k.alpha, k.stamp) == (key.width, key.height, key.alpha, key.stamp) && outputs.iter().all(|o| l.outputs.contains(o));
            let last = self.looks.iter().find(|(k, l)| was(k, l)).and_then(|(_, l)| l.last.as_ref());
            let last = last.filter(|_| theirs.iter().all(|b| b.sink.snapshot().last_rev.is_some()));
            let last = last.map(|l| Shown { scene: l.scene.clone(), opacity: l.opacity, frame: l.frame.clone(), problem: l.problem, fade: None, overtaken: l.overtaken });
            new.push((key, LookState { id: LookId(self.next_look), last, outputs, gap }));
            self.next_look += 1;
        }
        for (key, outputs, gap) in known {
            if let Some(l) = self.looks.get_mut(&key) {
                (l.outputs, l.gap) = (outputs, gap);
            }
        }
        self.looks.extend(new);
        self.looks.retain(|k, _| want.bindings.iter().any(|b| b.look == *k));
        self.stages.retain(|size, _| self.looks.keys().any(|k| (k.width, k.height) == *size));
    }

    /// Bring every output up to date with `job`. Returns what the operator must know.
    fn turn(&mut self, job: &Job) -> Option<Problem> {
        let want = &job.want;
        self.only_moving = job.only_moving;
        self.pressed = job.pressed.filter(|_| !job.force && !self.shared.cuts_only);
        if job.force {
            self.overtaken();
        }
        self.open_looks(want);
        self.films.update(&self.shared, want);
        let mut problem = None;
        let mut todo: Vec<(LookKey, ProgramScene, Todo)> = Vec::new();
        let text_free = want.is_text_free();
        // Every output shows the same step; one with fewer parts stays on its last (OUT-08).
        for key in want.looks() {
            if !want.themes.contains_key(&key.theme) && !text_free {
                problem = Some(Problem::PlainTheme);
            }
            let theme = self.shared.theme(want, &key.theme);
            let live = key.live(&want.state);
            let step = if want.page.0 == live.rev { want.page.1 } else { 0 };
            let parts = if text_free || !key.shown { None } else { self.shared.split(live, &theme, key.width, key.height) };
            let mut scene = ProgramScene::derive(&key.state(&want.state), &theme, &key.spec(), parts.as_deref(), step);
            scene.image = self.films.background(&self.shared, want, &scene);
            let last = self.looks.get(&key).and_then(|l| l.last.as_ref());
            let same = last.is_some_and(|l| l.scene.same_apart_from_video(&scene));
            if job.only_moving && !same {
                // It could not be drawn, and is tried again before long. A fade to what came
                // before it still goes on.
                problem = Some(Problem::HoldingLastPicture);
                match last {
                    Some(l) if l.fade.as_ref().is_some_and(|f| f.next <= Instant::now()) => scene = l.scene.clone(),
                    _ => continue,
                }
            }
            if let Some(l) = last.filter(|l| !l.overtaken && l.opacity == want.fade && (l.scene == scene || l.fade.is_some() && same)) {
                problem = l.problem.or(problem);
                let frame = l.frame.clone();
                // Whether a fade is due its next picture, and whether that needs drawing.
                let step = l.fade.as_ref().filter(|f| f.next <= Instant::now()).map(|f| f.over.is_some() || l.scene != scene);
                let frame = self.renew(want, &key, frame)?; // (this thread was replaced)
                self.publish(want, &key, &frame); // for an output that just joined
                match step {
                    None => _ = self.shared.stats.skipped.fetch_add(1, Relaxed),
                    Some(true) => todo.push((key, scene, Todo::Step)),
                    Some(false) => problem = self.step(want, &key, scene).ok()?.or(problem),
                }
                continue;
            }
            match picture::flat_colour(&scene) {
                Some(colour) => {
                    let rev = self.next_rev()?; // (this thread was replaced)
                    self.show(want, &key, scene, rev, picture::flat(key.width, key.height, colour, want.fade, key.alpha), Instant::now(), None);
                }
                None => todo.push((key, scene, Todo::Draw)),
            }
        }
        for (key, scene, what) in todo {
            // The words come first: a video can wait for its next picture.
            if self.shared.mail.clear_is_waiting(job.seq) || (job.only_moving && !self.shared.mail.is_latest(job.seq)) {
                return problem; // this picture is already out of date; the next turn starts at once
            }
            let done = match what {
                Todo::Draw => self.draw(want, &key, scene),
                Todo::Step => self.step(want, &key, scene),
            };
            match done {
                Ok(p) => problem = p.or(problem),
                Err(()) => return None,
            }
        }
        if !job.only_moving {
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
            let Some(rev) = self.next_rev() else { return Err(()) };
            let mut drawn = picture.clone();
            drawn.stamp = key.stamp.then_some(rev as u16);
            match self.try_draw(key, drawn) {
                Ok(px) => {
                    let px = picture::finish(px, want.fade, key.alpha);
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
            let Some(rev) = self.next_rev() else { return Err(()) };
            let px = picture::flat(key.width, key.height, picture::nearest_colour(&scene), want.fade, key.alpha);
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
        while fault == Some(Fault::Hold) && self.shared.mail.held(self.epoch) {
            std::thread::sleep(Duration::from_millis(5));
        }
        if fault == Some(Fault::Error) {
            return Err(DrawError::Failed);
        }
        let (stages, gpu) = (&mut self.stages, &mut self.gpu);
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            let stage = match stages.entry((key.width, key.height)) {
                Entry::Occupied(s) => s.into_mut(),
                Entry::Vacant(none) => none.insert(Stage::new(key.width, key.height, gpu.clone())?),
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

    /// Nothing is changing: keep the pictures and the device, and let go of the rest.
    fn rest(&mut self) {
        for (_, stage) in self.stages.drain() {
            let _ = catch_unwind(AssertUnwindSafe(|| drop(stage)));
        }
        rhema_ndi::memory::give_back();
    }

    /// Let go of every stage and the device. They may be broken, so even this is guarded.
    fn drop_gpu(&mut self) {
        for (_, stage) in self.stages.drain() {
            let _ = catch_unwind(AssertUnwindSafe(|| drop(stage)));
        }
        let gpu = self.gpu.take();
        let _ = catch_unwind(AssertUnwindSafe(|| drop(gpu)));
    }

    /// Show a new picture, as its outputs are given it: at once, or as the end of a fade.
    #[allow(clippy::too_many_arguments)]
    fn show(&mut self, want: &Desired, key: &LookKey, scene: ProgramScene, rev: u64, to: Arc<[u8]>, started: Instant, problem: Option<Problem>) {
        let Some(look) = self.looks.get_mut(key) else { return };
        let mut motion = Motion::None;
        let mut fade = match (&mut look.last, self.pressed) {
            (Some(l), _) if l.scene.same_apart_from_video(&scene) => {
                motion = if l.fade.is_some() { Motion::Fade } else if self.only_moving && !l.overtaken { Motion::Video } else { Motion::None };
                l.fade.take().map(|f| f.with(to.clone()))
            }
            (Some(l), Some(pressed)) if !l.overtaken && problem.is_none() => Fade::begin(l, &scene, &to, pressed, look.gap),
            _ => None,
        };
        let now = Instant::now();
        let px = match &mut fade {
            Some(f) if f.weight(now) < fade::FULL => {
                if f.next <= now {
                    f.advance(now);
                }
                f.mixed(&to, f.weight(now), key.alpha)
            }
            _ => {
                if motion == Motion::Fade {
                    motion = Motion::None; // its last picture: every sink must show it
                }
                fade = None;
                to
            }
        };
        self.put(want, key, scene, rev, px, started, problem, fade, motion);
    }

    /// Send finished pixels to the outputs of `key`, and remember them.
    #[allow(clippy::too_many_arguments)]
    fn put(&mut self, want: &Desired, key: &LookKey, scene: ProgramScene, rev: u64, mut px: Arc<[u8]>, started: Instant, problem: Option<Problem>, fade: Option<Fade>, motion: Motion) {
        let Some(look) = self.looks.get(key) else { return };
        if key.stamp {
            // A mixed picture has a mixture of two of them.
            picture::put_stamp(Arc::make_mut(&mut px), key.width, key.height, rev as u16);
        }
        let pages = scene.text.as_ref().map_or((0, 1), |t| (t.page as u16, t.pages as u16));
        let frame = self.shared.frame(want, key, look.id, rev, pages, px, started, motion);
        self.publish(want, key, &frame);
        if let Some(ls) = self.looks.get_mut(key) {
            ls.last = Some(Shown { scene, opacity: want.fade, frame, problem, fade, overtaken: false });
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
            if self.shared.split_for(&job.want, &l).is_some_and(|(theme, p)| p.cuts_text(&theme, l.width, l.height, &RuneMeasurer)) {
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
