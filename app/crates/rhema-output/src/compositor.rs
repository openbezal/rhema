//! The compositor thread (OUT-01..03, ARCH §6): owns one headless `Stage` per distinct Look,
//! renders only when a Look's scene changes, converts alpha once per Look, and fans the same
//! `Arc<Frame>` out to every sink of that Look.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::Receiver;
use std::time::Instant;

use rhema_core::{ClearMode, Live, LiveContent, PresentRev, ProgramState};
use rhema_ndi::AlphaMode;
use rhema_program::theme::{self, Background};
use rhema_program::{BackgroundImage, KeyedBlack, LookSpec, Pagination, ProgramScene, RuneMeasurer, Stage, Theme};
use rune::Gpu;

use crate::frame::{Frame, FrameRev, LookId};
use crate::sink::Sink;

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

/// A sink attached to a Look.
#[derive(Clone)]
pub(crate) struct Binding {
    pub look: LookKey,
    pub sink: Arc<dyn Sink>,
    pub main: bool,
}

pub(crate) enum Cmd {
    Submit { state: Arc<ProgramState>, trace: u64, at: Instant, epoch_ms: u64 },
    Page { rev: PresentRev, page: usize },
    Themes(Vec<Arc<Theme>>),
    Image { asset: String, pixels: rune::Pixels },
    Bindings(Vec<Binding>),
    Stop,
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
    /// Page count of the content at `pages_rev` (for the Live monitor's "page n / m").
    pub pages_rev: AtomicU64,
    pub pages: AtomicU64,
    pub page: AtomicU64,
}

struct LookState {
    id: LookId,
    stage: Option<Stage>,
    last_scene: Option<ProgramScene>,
    last_frame: Option<Arc<Frame>>,
}

/// What a page split depends on: the content, and the theme and size of every bound Look (the
/// main output's first).
type PageKey = (PresentRev, Vec<(String, u64, u32, u32)>);

pub(crate) struct Compositor {
    state: Arc<ProgramState>,
    trace: u64,
    accepted_at: Instant,
    epoch_ms: u64,
    page: (PresentRev, usize),
    themes: HashMap<String, Arc<Theme>>,
    images: HashMap<String, rune::Pixels>,
    bindings: Vec<Binding>,
    looks: HashMap<LookKey, LookState>,
    next_look: u32,
    rev: u64,
    gpu: Option<Arc<Gpu>>,
    pagination: Option<(PageKey, Option<Pagination>)>,
    stats: Arc<CompositorStats>,
    safe: Arc<Theme>,
}

/// After a restart nothing is on air: outputs open in Clear (OUT-65).
pub fn initial_state() -> ProgramState {
    ProgramState { live: Live { rev: PresentRev(0), content: LiveContent::Cleared(ClearMode::Transparent), by_operator: true }, on_air: false, black: false }
}

impl Compositor {
    pub fn new(stats: Arc<CompositorStats>, themes: Vec<Arc<Theme>>) -> Self {
        Compositor {
            state: Arc::new(initial_state()),
            trace: 0,
            accepted_at: Instant::now(),
            epoch_ms: 0,
            page: (PresentRev(0), 0),
            themes: themes.into_iter().map(|t| (t.id.clone(), t)).collect(),
            images: HashMap::new(),
            bindings: Vec::new(),
            looks: HashMap::new(),
            next_look: 1,
            rev: 0,
            gpu: None,
            pagination: None,
            stats,
            safe: Arc::new(Theme::safe()),
        }
    }

    pub fn run(mut self, rx: Receiver<Cmd>) {
        while let Ok(cmd) = rx.recv() {
            let Some(mut dirty) = self.apply(cmd) else { return };
            let mut rebind = dirty.1;
            // Coalesce everything already queued: only the latest state is rendered.
            while let Ok(cmd) = rx.try_recv() {
                let Some(d) = self.apply(cmd) else { return };
                dirty.0 |= d.0;
                rebind |= d.1;
            }
            if dirty.0 || rebind {
                self.render_all(rebind);
            }
        }
    }

    /// Returns `(dirty, rebind)`, or `None` to stop.
    fn apply(&mut self, cmd: Cmd) -> Option<(bool, bool)> {
        Some(match cmd {
            Cmd::Submit { state, trace, at, epoch_ms } => {
                self.state = state;
                self.trace = trace;
                self.accepted_at = at;
                self.epoch_ms = epoch_ms;
                (true, false)
            }
            Cmd::Page { rev, page } => {
                self.page = (rev, page);
                (true, false)
            }
            Cmd::Themes(ts) => {
                self.themes = ts.into_iter().map(|t| (t.id.clone(), t)).collect();
                (true, false)
            }
            Cmd::Image { asset, pixels } => {
                self.images.insert(asset, pixels);
                (true, false)
            }
            Cmd::Bindings(b) => {
                self.bindings = b;
                self.looks.retain(|k, _| self.bindings.iter().any(|b| &b.look == k));
                (true, true)
            }
            Cmd::Stop => return None,
        })
    }

    fn theme(&self, id: &str) -> Arc<Theme> {
        self.themes.get(id).cloned().unwrap_or_else(|| self.safe.clone())
    }

    /// Page breaks against the main output's theme and size, with enough pages that every
    /// other output can show them too (OUT-07); cached per content rev and set of Looks.
    fn pagination(&mut self) -> Option<Pagination> {
        let main = self.bindings.iter().find(|b| b.main).or(self.bindings.first())?.look.clone();
        let theme = self.theme(&main.theme);
        let mut others: Vec<(Arc<Theme>, u32, u32)> = Vec::new();
        for b in &self.bindings {
            let t = self.theme(&b.look.theme);
            let same_as_main = t.id == theme.id && (b.look.width, b.look.height) == (main.width, main.height);
            if !same_as_main && !others.iter().any(|(o, w, h)| o.id == t.id && (*w, *h) == (b.look.width, b.look.height)) {
                others.push((t, b.look.width, b.look.height));
            }
        }
        let look_key = |t: &Theme, w: u32, h: u32| (t.id.clone(), t.rev, w, h);
        let mut looks = vec![look_key(&theme, main.width, main.height)];
        looks.extend(others.iter().map(|(t, w, h)| look_key(t, *w, *h)));
        let key: PageKey = (self.state.live.rev, looks);
        if let Some((k, p)) = &self.pagination
            && *k == key
        {
            return p.clone();
        }
        let other_looks: Vec<(&Theme, u32, u32)> = others.iter().map(|(t, w, h)| (&**t, *w, *h)).collect();
        let p = Pagination::compute_shared(&self.state.live.content, &theme, main.width, main.height, &other_looks, &RuneMeasurer);
        self.pagination = Some((key, p.clone()));
        p
    }

    fn render_all(&mut self, rebind: bool) {
        let pages = self.pagination();
        let page = if self.page.0 == self.state.live.rev { self.page.1 } else { 0 };
        let n = pages.as_ref().map_or(1, Pagination::pages);
        self.stats.pages_rev.store(self.state.live.rev.0, Relaxed);
        self.stats.pages.store(n as u64, Relaxed);
        self.stats.page.store(page.min(n - 1) as u64, Relaxed);

        let mut keys: Vec<LookKey> = Vec::new();
        for b in &self.bindings {
            if !keys.contains(&b.look) {
                keys.push(b.look.clone());
            }
        }
        for key in keys {
            let theme = self.theme(&key.theme);
            let spec = LookSpec { width: key.width, height: key.height, keyed: key.alpha.is_keyed(), keyed_black: key.keyed_black, stamp: key.stamp };
            let mut scene = ProgramScene::derive(&self.state, &theme, &spec, pages.as_ref(), page);
            if let Background::Image { asset, .. } = &theme.background {
                scene.image = self.images.get(asset).map(|px| BackgroundImage { asset: asset.clone(), pixels: px.clone() });
            }
            let next_look = &mut self.next_look;
            let ls = self.looks.entry(key.clone()).or_insert_with(|| {
                let id = LookId(*next_look);
                *next_look += 1;
                LookState { id, stage: None, last_scene: None, last_frame: None }
            });
            if ls.last_scene.as_ref() == Some(&scene) {
                self.stats.skipped.fetch_add(1, Relaxed);
                if rebind && let Some(f) = &ls.last_frame {
                    for b in self.bindings.iter().filter(|b| b.look == key) {
                        b.sink.submit(f.clone());
                    }
                }
                continue;
            }
            let rev = self.rev + 1;
            let mut drawn = scene.clone();
            if key.stamp {
                drawn.stamp = Some(rev as u16);
            }
            let t = Instant::now();
            let stage = match ls.stage.as_mut() {
                Some(s) => s,
                None => match Stage::new(key.width, key.height, self.gpu.clone()) {
                    Ok(s) => {
                        if self.gpu.is_none() {
                            self.gpu = Some(s.gpu());
                        }
                        ls.stage.insert(s)
                    }
                    Err(_) => {
                        self.stats.errors.fetch_add(1, Relaxed);
                        continue; // outputs keep their last frame (ARCH-23)
                    }
                },
            };
            let rgba = match stage.render(Arc::new(drawn.clone())) {
                Ok(f) => f,
                Err(_) => {
                    // OUT-17: fall back to the safe theme; if even that fails, hold the last frame.
                    self.stats.errors.fetch_add(1, Relaxed);
                    let mut safe = drawn.clone();
                    safe.theme = self.safe.clone();
                    safe.image = None;
                    match stage.render(Arc::new(safe)) {
                        Ok(f) => f,
                        Err(_) => continue,
                    }
                }
            };
            let mut bytes = rgba.bytes;
            rhema_ndi::alpha::from_straight_in_place(&mut bytes, key.alpha);
            self.rev = rev;
            let render_us = t.elapsed().as_micros() as u32;
            let (pg, pgs) = scene.text.as_ref().map_or((0, 1), |t| (t.page as u16, t.pages as u16));
            let frame = Arc::new(Frame {
                look: ls.id,
                rev: FrameRev(rev),
                present_rev: self.state.live.rev,
                page: pg,
                pages: pgs,
                trace: self.trace,
                width: rgba.width,
                height: rgba.height,
                alpha: key.alpha,
                pixels: Arc::from(bytes),
                accepted_at: self.accepted_at,
                ready_at: Instant::now(),
                accepted_epoch_ms: self.epoch_ms,
                render_us,
                metadata: Frame::metadata_xml(ls.id, FrameRev(rev), self.state.live.rev, pg, pgs, self.trace, self.epoch_ms),
            });
            self.stats.renders.fetch_add(1, Relaxed);
            self.stats.last_render_us.store(render_us as u64, Relaxed);
            self.stats.frame_rev.store(rev, Relaxed);
            for b in self.bindings.iter().filter(|b| b.look == key) {
                b.sink.submit(frame.clone());
            }
            ls.last_scene = Some(scene);
            ls.last_frame = Some(frame);
        }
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
