//! Runs the outputs: takes the operator's settings from the desk, drives `rhema-output` and the
//! full-screen windows, and reports back what is really happening.
//!
//! The UI thread only posts wishes ([`lane`]), moves windows ([`screens`]) and collects news.
//! [`OutputsHandle`] is the desk's side; [`OutputsHandle::sink`] takes `Core`'s effects.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use rhema_core::{Desk, OutputId, OutputKind, OutputSettings, OutputSpec, PresentRev, ProgramState};
use rhema_output::{omt_out, SinkState, AlphaMode, FrameRate, KeyedBlack, LoadOptions, OutputConfig, OutputKind as Transport, OutputService, PacedFactory, PartLook, ServiceOptions, ThemeAssets, Uses, Videos};
use rhema_ui::outputs::{DisplayChoice, OutputEvent, OutputsControl, Parts, WordEnds};
use rhema_ui::themes::ThemesChanged;
use rune::Pixels;

use crate::effects::OutputSink;

pub mod fake;
mod lane;
pub mod rune_screens;
mod screens;
mod status;

pub use screens::{ScreenHost, ScreenWindow, WindowState};

use lane::{Errors, Lane, Want};
use screens::{ScreenStates, Screens};
use status::Status;

/// Wakes the desk so it collects news. Called from any thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;
/// Makes the sender of a feed in tests and the demo, instead of NDI or OMT.
pub type FakeFeed = Arc<dyn Fn(&str) -> PacedFactory + Send + Sync>;

pub struct Options {
    pub ndi: LoadOptions,
    pub omt: omt_out::LoadOptions,
    /// `Some` = nothing is ever sent to the network.
    pub fake_feed: Option<FakeFeed>,
    /// What to start with, until the saved settings arrive.
    pub settings: OutputSettings,
    /// Shared with the theme builder.
    pub videos: Videos,
    pub wake: Wake,
}

/// The desk's own pictures use ids far above any configured output's.
const DESK_BASE: u32 = 1 << 30;
const PREVIEW: OutputId = OutputId(DESK_BASE);
/// How soon to look again at a window that is opening.
const WINDOW_STEP: Duration = Duration::from_millis(16);

/// The longest quitting waits for the feeds to end.
const CLOSING: Duration = Duration::from_secs(2);

/// How often to check which display the desk is on.
const DESK_CHECK: Duration = Duration::from_millis(500);

fn uses(o: &OutputSpec) -> Uses {
    Uses { bible: o.bible, songs: o.songs, song_theme: Some(o.theme_for(Desk::Songs).to_owned()) }
}

fn desk_id(id: OutputId) -> OutputId {
    OutputId(DESK_BASE + 1 + id.0)
}

fn rate(fps: u32) -> FrameRate {
    match fps {
        24 => FrameRate::Fps24,
        25 => FrameRate::Fps25,
        60 => FrameRate::Fps60,
        _ => FrameRate::Fps30,
    }
}

pub struct OutputsHandle {
    // Dropped first to last: windows, then the threads using the services, then the services.
    screens: Screens,
    status: Status,
    lanes: BTreeMap<OutputId, Lane>,
    desk: Lane,
    live: Arc<OutputService>,
    preview: Arc<OutputService>,
    omt: omt_out::LoadOptions,
    fake_feed: Option<FakeFeed>,
    initial: OutputSettings,
    wake: Wake,
    settings: OutputSettings,
    /// The page Preview was last drawn for.
    preview_of: Desk,
    errors: Errors,
    /// The desk's copy of each output's picture.
    pictures: BTreeMap<OutputId, Pixels>,
    news: Receiver<OutputEvent>,
    waiting: Vec<OutputEvent>,
    /// The displays as last told to the desk, and when.
    choices: (Vec<DisplayChoice>, Instant),
}

/// Hands the program to the outputs. Never blocks: only the latest state is kept.
pub struct Sink {
    live: Arc<OutputService>,
    /// Draws the Preview monitor; it needs the same themes.
    preview: Arc<OutputService>,
}

impl OutputSink for Sink {
    fn render(&mut self, program: Arc<ProgramState>, part: Option<u16>) {
        self.live.submit_at(program, usize::from(part.unwrap_or(0)));
    }
    fn part(&mut self, rev: PresentRev, part: u16) {
        self.live.set_page(rev, usize::from(part));
    }
    fn fade(&mut self, thousandths: u16) {
        self.live.set_fade(thousandths);
    }
    fn themes(&mut self, t: ThemesChanged) {
        let moved = t.moved.as_ref().map(|(from, to)| (from.as_str(), to.as_str()));
        for svc in [&self.live, &self.preview] {
            let assets = ThemeAssets { images: t.images.clone(), videos: t.videos.clone() };
            svc.change_themes(t.themes.iter().map(|t| (**t).clone()), assets, moved);
        }
    }
}

impl OutputsHandle {
    pub fn start(options: Options, host: Box<dyn ScreenHost>) -> Result<OutputsHandle, String> {
        let words = |e: &dyn std::fmt::Display| format!("Outputs could not start: {e}");
        let (tx, news) = channel();
        let bell = status::Bell::default();
        let service = |ndi: LoadOptions, cuts_only: bool| {
            let (bell, videos) = (bell.clone(), options.videos.clone());
            OutputService::start(ServiceOptions { ndi, videos, cuts_only, on_change: Some(Arc::new(move || bell.ring())), ..ServiceOptions::default() }).map(Arc::new).map_err(|e| words(&e))
        };
        let (live, preview) = (service(options.ndi, false)?, service(LoadOptions::default(), true)?);
        let (errors, screen_states) = (Errors::default(), ScreenStates::default());
        let ring: Arc<dyn Fn() + Send + Sync> = Arc::new({
            let bell = bell.clone();
            move || bell.ring()
        });
        let desk = Lane::start("desk", live.clone(), errors.clone(), ring).map_err(|e| words(&e))?;
        let status = Status::start(bell, live.clone(), preview.clone(), errors.clone(), screen_states.clone(), tx, options.wake.clone()).map_err(|e| words(&e))?;
        let screens = Screens::new(host, screen_states);
        let choices = (screens.choices(), Instant::now());
        let waiting = vec![OutputEvent::Displays(choices.0.clone())];
        Ok(OutputsHandle {
            screens,
            status,
            lanes: BTreeMap::new(),
            desk,
            live,
            preview,
            omt: options.omt,
            fake_feed: options.fake_feed,
            initial: options.settings,
            wake: options.wake,
            settings: OutputSettings { outputs: vec![], ..OutputSettings::default() },
            preview_of: Desk::Bible,
            errors,
            pictures: BTreeMap::new(),
            news,
            waiting,
            choices,
        })
    }

    pub fn sink(&self) -> Sink {
        Sink { live: self.live.clone(), preview: self.preview.clone() }
    }

    pub fn initial_settings(&self) -> OutputSettings {
        self.initial.clone()
    }

    #[cfg(test)]
    pub fn service(&self) -> &Arc<OutputService> {
        &self.live
    }

    /// The size an output draws at: its display's own pixels (OUT-22), or the feed's size.
    fn size(&self, o: &OutputSpec) -> (u32, u32) {
        let size = match o.kind {
            OutputKind::Ndi | OutputKind::Omt => o.size,
            OutputKind::Display => self.screens.find(o.display.as_ref()).or(o.display.as_ref()).map_or((1920, 1080), |d| d.size),
        };
        if size.0 == 0 || size.1 == 0 { (1920, 1080) } else { size }
    }

    /// How an output looks, with nowhere to send it yet.
    fn look(&self, o: &OutputSpec, kind: Transport) -> OutputConfig {
        let (width, height) = self.size(o);
        let see_through = o.kind.is_feed() && o.see_through;
        OutputConfig {
            kind,
            width,
            height,
            alpha: if see_through { AlphaMode::Straight } else { AlphaMode::None },
            theme: o.theme.clone(),
            uses: uses(o),
            keyed_black: if see_through && !o.solid_black { KeyedBlack::Transparent } else { KeyedBlack::Opaque },
            stamp: false,
        }
    }

    fn transport(&mut self, o: &OutputSpec) -> Transport {
        match (o.kind, &self.fake_feed) {
            (OutputKind::Display, _) => {
                let (pixels, on_display) = self.screens.target(o.id);
                Transport::Projector { pixels, on_display }
            }
            (OutputKind::Ndi, None) => Transport::Ndi { source_name: o.name.clone(), rate: rate(o.fps) },
            (OutputKind::Omt, None) => omt_out::transport(&o.name, rate(o.fps), self.omt.clone()),
            (OutputKind::Ndi | OutputKind::Omt, Some(f)) => Transport::Paced { name: o.name.clone(), rate: rate(o.fps), factory: f(&o.name) },
        }
    }

    fn lane(&mut self, id: OutputId) -> Option<&Lane> {
        if !self.lanes.contains_key(&id) {
            let ring = self.status.ring();
            match Lane::start(&id.0.to_string(), self.live.clone(), self.errors.clone(), ring) {
                Ok(l) => {
                    self.lanes.insert(id, l);
                }
                Err(e) => {
                    self.errors.lock().insert(id, e.to_string());
                }
            }
        }
        self.lanes.get(&id)
    }

    /// Ask one output's thread to bring it in line with its settings.
    fn start_or_stop(&mut self, o: &OutputSpec, restart: bool) {
        let want = if o.enabled {
            let kind = self.transport(o);
            Want::Run { config: self.look(o, kind), restart }
        } else {
            Want::Off
        };
        if let Some(l) = self.lane(o.id) {
            l.want(o.id, want);
        }
    }

    fn part_looks(&self, of: &[OutputId]) -> Vec<(OutputId, PartLook)> {
        let looks = of.iter().filter_map(|id| self.settings.get(*id)).map(|o| {
            let (width, height) = self.size(o);
            (o.id, PartLook { theme: o.theme.clone(), uses: uses(o), width, height })
        });
        looks.collect()
    }

    /// The pictures the desk shows: every running output's and the monitored ones'. They use the
    /// output's own look, so they cost no extra drawing and show exactly what it sends.
    fn update_desk(&mut self) {
        let settings = self.settings.clone();
        let monitored = [Desk::Bible, Desk::Songs].map(|d| settings.monitored(d).map(|m| m.id));
        let shown: Vec<&OutputSpec> = settings.outputs.iter().filter(|o| o.enabled || monitored.contains(&Some(o.id))).collect();
        let gone: Vec<OutputId> = self.pictures.keys().filter(|id| !shown.iter().any(|o| o.id == **id)).copied().collect();
        for id in gone {
            self.pictures.remove(&id);
            self.desk.want(desk_id(id), Want::Off);
        }
        for o in shown {
            let px = self.pictures.entry(o.id).or_default().clone();
            let config = self.look(o, Transport::Monitor(px));
            self.desk.want(desk_id(o.id), Want::Run { config, restart: false });
        }
        self.waiting.push(OutputEvent::Pictures(self.pictures.clone()));
        self.waiting.push(OutputEvent::Screens(self.screens.pictures()));
        // Preview says how many parts the staged verse will have on each of them (OUT-08).
        let ids: Vec<OutputId> = settings.outputs.iter().filter(|o| o.enabled || monitored.contains(&Some(o.id))).map(|o| o.id).collect();
        self.preview.count_parts_for(self.part_looks(&ids));
        self.update_preview();
    }

    /// Preview looks like the output that Main output shows, so the two can be compared.
    fn update_preview(&mut self) {
        let Some(o) = self.settings.monitored(self.preview_of).cloned() else { return };
        let first = self.status.preview.lock().is_none();
        let px = self.status.preview.lock().get_or_insert_with(Pixels::default).clone();
        // What is staged is always shown, even if that output would not.
        let look = self.look(&o, Transport::Monitor(px.clone()));
        let config = OutputConfig { uses: Uses { bible: true, songs: true, ..look.uses }, ..look };
        // Monitors start and stop at once: there is no sender to wait for.
        let _ = self.preview.configure(PREVIEW, config);
        if first {
            self.waiting.push(OutputEvent::PreviewPicture(px));
        }
    }

    /// Tell the desk about the displays, and which one it is on itself: it may have been moved.
    fn list_displays(&mut self) {
        if self.choices.1.elapsed() < DESK_CHECK {
            return;
        }
        let now = self.screens.choices();
        if now != self.choices.0 {
            self.waiting.push(OutputEvent::Displays(now.clone()));
        }
        self.choices = (now, Instant::now());
    }

    /// The displays changed, or a window is opening: move windows and resize pictures.
    fn step_screens(&mut self, displays_changed: bool) {
        self.screens.step(&self.settings);
        if displays_changed {
            // A display may have come back with another size.
            for o in self.settings.clone().outputs.iter().filter(|o| o.enabled && o.kind == OutputKind::Display) {
                self.start_or_stop(o, false);
            }
            self.update_desk();
        }
        self.waiting.extend(self.screens.notices.drain(..).map(OutputEvent::Notice));
    }
}

impl OutputsControl for OutputsHandle {
    fn apply(&mut self, settings: &OutputSettings) {
        let settings = &settings.in_use();
        let old = std::mem::replace(&mut self.settings, settings.clone());
        // Windows first: one that is turned off leaves the screen before its picture stops.
        self.screens.step(settings);
        for o in &old.outputs {
            if settings.get(o.id).is_none() {
                if let Some(l) = self.lanes.remove(&o.id) {
                    l.want(o.id, Want::Off);
                    l.retire();
                }
                self.errors.lock().remove(&o.id);
            }
        }
        for o in &settings.outputs {
            if old.get(o.id) != Some(o) {
                self.start_or_stop(o, false);
            }
        }
        self.update_desk();
        self.waiting.extend(self.screens.notices.drain(..).map(OutputEvent::Notice));
        self.status.outputs(settings);
    }

    fn retry(&mut self, id: Option<OutputId>) {
        match id.and_then(|id| self.settings.get(id).cloned()) {
            Some(o) => {
                self.screens.retry(o.id);
                self.start_or_stop(&o, true);
                self.step_screens(false);
            }
            None => {
                self.live.redraw();
                self.preview.redraw();
            }
        }
        self.status.ring()();
    }

    fn preview(&mut self, program: Arc<ProgramState>) {
        let desk = program.desk;
        self.preview.submit(program);
        if std::mem::replace(&mut self.preview_of, desk) != desk {
            self.update_preview();
        }
    }

    fn parts(&self, of: &[OutputId]) -> (PresentRev, Parts) {
        let p = self.live.count_now(&self.part_looks(of));
        (p.rev, Parts(p.by_output.into_iter().collect()))
    }

    fn word_ends(&self, id: OutputId) -> Option<(PresentRev, WordEnds)> {
        let (_, look) = self.part_looks(&[id]).pop()?;
        let (rev, w) = self.live.word_ends_now(&look)?;
        Some((rev, WordEnds { primary: w.primary, secondary: w.secondary }))
    }

    fn preview_parts(&self, of: &[OutputId]) -> Parts {
        Parts(self.preview.count_now(&self.part_looks(of)).by_output.into_iter().collect())
    }

    fn poll(&mut self) -> Vec<OutputEvent> {
        if self.screens.is_busy() {
            self.step_screens(false);
            if self.screens.is_busy() {
                self.status.wake_after(WINDOW_STEP);
            } else {
                self.status.ring()();
            }
        }
        if self.status.take_displays_changed() && self.screens.refresh() {
            self.step_screens(true);
            self.choices.1 = Instant::now().checked_sub(DESK_CHECK).unwrap_or_else(Instant::now);
            self.status.ring()();
        }
        self.list_displays();
        let mut out = std::mem::take(&mut self.waiting);
        for n in self.news.try_iter() {
            self.status.heard();
            out.push(n);
        }
        out
    }

    fn watched(&mut self, outputs: bool, preview: bool) {
        self.live.set_watched(outputs);
        self.preview.set_watched(preview);
    }

    fn displays_changed(&mut self) {
        self.status.displays_flag().store(true, Ordering::Relaxed);
    }

    fn close(&mut self) {
        for o in self.settings.outputs.iter().filter(|o| o.enabled && o.kind.is_feed()) {
            if let Some(l) = self.lanes.get(&o.id) {
                l.want(o.id, Want::Off);
            }
        }
        let end = Instant::now() + CLOSING;
        while Instant::now() < end && !self.lanes.values().all(Lane::is_idle) {
            std::thread::sleep(Duration::from_millis(5));
        }
        omt_out::close();
    }

    fn is_settled(&self) -> bool {
        let lanes = self.lanes.values().all(Lane::is_idle) && self.desk.is_idle();
        let drawn = self.live.wait_idle(Duration::ZERO) && self.preview.wait_idle(Duration::ZERO);
        let sending = self.live.status().iter().all(|s| {
            let feed = self.settings.get(s.id).is_some_and(|o| o.enabled && o.kind.is_feed());
            !feed || s.state != SinkState::Live || (s.stats.sent > 0 && self.status.knows_receivers(s.id, s.stats.connections))
        });
        lanes && sending && !self.screens.is_busy() && drawn && self.waiting.is_empty() && self.status.is_heard()
    }
}

impl OutputsHandle {
    /// Tells the service that displays came or went. Call it on the UI thread at any time.
    pub fn display_listener(&self) -> impl Fn() + 'static {
        let (flag, wake) = (self.status.displays_flag(), self.wake.clone());
        move || {
            flag.store(true, Ordering::Relaxed);
            wake();
        }
    }
}

impl Drop for OutputsHandle {
    fn drop(&mut self) {
        self.screens.close_all();
    }
}

#[cfg(test)]
mod tests;
