//! The capture actor (STT-03..07, STT-14..17).
//!
//! One dedicated thread owns the OS stream: it opens it, drops it and runs the pipeline, meter,
//! quiet detector, watchdog, device fallback and switch-back. Stop sends a command and joins the
//! thread (≤ 2 s). A [`Capturer`] runs at most one capture thread at a time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::Frame;
use crate::backend::{
    Backend, ListError, OpenError, OpenedStream, RawSink, StreamFormat, StreamMsg,
};
use crate::channel::ChannelMode;
use crate::device::{
    DEFAULT_LOOPBACK_PATTERNS, DeviceInfo, DeviceKey, SelectionMatch, fallback_order, match_saved,
};
use crate::meter::{LevelMeter, MeterReading};
use crate::pipeline::Pipeline;
use crate::queue::{FrameSender, QueueStats, frame_channel};
use crate::quiet::{QuietChange, QuietDetector};

/// Time constants of the actor. Defaults are the spec values; tests shrink them.
#[derive(Debug, Clone)]
pub struct Timings {
    /// How long a missing/busy/failed device is retried before falling back (STT-04/05).
    pub open_retry: Duration,
    /// Pause between open attempts.
    pub open_retry_interval: Duration,
    /// No frames for this long counts as a lost stream (STT-07).
    pub no_frames: Duration,
    /// While on a fallback device, probe the selected device this often (STT-05).
    pub probe_every: Duration,
    /// Delays before rebuilding a stream that again delivered nothing (STT-07), capped at the last.
    pub rebuild_backoff: Vec<Duration>,
    /// Housekeeping granularity.
    pub tick: Duration,
    /// Window for the "falling behind" drop ratio (STT-16).
    pub behind_window: Duration,
    /// Maximum wait for the thread to finish on stop (STT-06).
    pub stop_timeout: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            open_retry: Duration::from_secs(3),
            open_retry_interval: Duration::from_millis(250),
            no_frames: Duration::from_secs(2),
            probe_every: Duration::from_secs(2),
            rebuild_backoff: [750, 1_500, 3_000, 5_000]
                .map(Duration::from_millis)
                .to_vec(),
            tick: Duration::from_millis(10),
            behind_window: Duration::from_secs(10),
            stop_timeout: Duration::from_secs(2),
        }
    }
}

/// What to capture and how.
#[derive(Debug, Clone)]
pub struct CaptureConfig {
    /// The operator's saved device; `None` means the OS default input.
    pub selected: Option<DeviceKey>,
    /// "If unavailable, use", in order (§4.2 step 1).
    pub fallback: Vec<DeviceKey>,
    /// Loopback name patterns skipped in fallback step 3.
    pub loopback_patterns: Vec<String>,
    /// "Switch to a working mic automatically" (default on, STT-04).
    pub auto_switch: bool,
    pub channel_mode: ChannelMode,
    pub gain_db: f32,
    /// Enables the "very quiet" warning (it only runs while transcribing, STT-15).
    pub transcribing: bool,
    /// Stop by itself after this long (Test mic: 60 s, STT-17).
    pub auto_stop: Option<Duration>,
    /// Frames buffered for the consumer before the oldest is dropped.
    pub frame_capacity: usize,
    pub timings: Timings,
}

/// Test mic stops by itself after this long (STT-17).
pub const TEST_MIC_LIMIT: Duration = Duration::from_secs(60);

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            selected: None,
            fallback: Vec::new(),
            loopback_patterns: DEFAULT_LOOPBACK_PATTERNS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            auto_switch: true,
            channel_mode: ChannelMode::Auto,
            gain_db: 0.0,
            transcribing: false,
            auto_stop: None,
            frame_capacity: 50,
            timings: Timings::default(),
        }
    }
}

/// Why capture moved off a device (§4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchReason {
    Missing,
    Busy,
    Lost,
}

/// Operator-visible audio notices (§4.7). Device names only; never keys.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioNotice {
    SendingSilence {
        device: String,
    },
    TooQuiet {
        device: String,
    },
    FallingBehind {
        drop_pct: f32,
    },
    Switched {
        from: String,
        to: String,
        reason: SwitchReason,
    },
    Returned {
        device: String,
    },
    NameMatched {
        device: String,
    },
}

/// Which notice cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    SendingSilence,
    TooQuiet,
    FallingBehind,
    Switched,
}

/// Why the capture thread ended.
#[derive(Debug, Clone, PartialEq)]
pub enum StopReason {
    Requested,
    /// The Test mic limit elapsed.
    AutoStop,
}

/// Events from the capture actor.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureEvent {
    /// Fixed 15 Hz meter reading (lossy).
    Level(MeterReading),
    Notice(AudioNotice),
    NoticeCleared(NoticeKind),
    /// The active device stopped delivering (error callback or no frames for 2 s).
    SourceLost {
        device: String,
        detail: String,
    },
    /// Capture is running on `device` again or on a new one.
    SourceActive {
        device: DeviceInfo,
    },
    /// A stream rebuild happened; `total` for diagnostics (STT-07).
    Rebuilt {
        total: u64,
    },
    Stopped(StopReason),
}

/// Capture could not start or stop.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CaptureError {
    #[error("No working microphone found")]
    NoInputDevice,
    /// Selected device failed and auto-switch is off. `suggestion` is the first fallback
    /// candidate, for "[Use X] [Choose…] [Cancel]".
    #[error("{device} unavailable ({reason})")]
    DeviceUnavailable {
        device: String,
        reason: OpenError,
        suggestion: Option<Box<DeviceInfo>>,
    },
    #[error(transparent)]
    List(#[from] ListError),
    #[error("a capture is already running")]
    AlreadyRunning,
    #[error("could not start the capture thread: {0}")]
    Spawn(String),
    #[error("capture thread did not stop within {0:?}")]
    StopTimeout(Duration),
}

/// Commands and stream data share one channel so the actor waits on a single receiver.
pub(crate) enum Msg {
    Stream(StreamMsg),
    SetGain(f32),
    SetChannelMode(ChannelMode),
    SetTranscribing(bool),
    Stop,
}

const MSG_CAPACITY: usize = 512;
const EVENT_CAPACITY: usize = 256;

/// Owns the right to run a capture thread. Hold one per app; at most one capture runs at a time
/// (STT-06).
pub struct Capturer<B: Backend> {
    backend: Arc<B>,
    busy: Arc<AtomicBool>,
}

impl<B: Backend> Capturer<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend: Arc::new(backend),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The device list (STT-01).
    pub fn devices(&self) -> Result<Vec<DeviceInfo>, ListError> {
        self.backend.devices()
    }

    /// Whether a capture thread is alive.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Opens the device (retrying, then falling back per config) and starts the capture thread.
    /// Blocks until capture runs or fails; a failure leaves no thread and no open device
    /// (STT-44). Fails with [`CaptureError::AlreadyRunning`] until the previous capture has been
    /// stopped and joined.
    pub fn start(&self, cfg: CaptureConfig) -> Result<CaptureHandle, CaptureError> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(CaptureError::AlreadyRunning);
        }
        let busy = self.busy.clone();
        let (msg_tx, msg_rx) = flume::bounded(MSG_CAPACITY);
        let (frames_tx, frames_rx) = frame_channel(cfg.frame_capacity);
        let (events_tx, events_rx) = flume::bounded(EVENT_CAPACITY);
        let (init_tx, init_rx) = flume::bounded::<Result<DeviceInfo, CaptureError>>(1);
        let (done_tx, done_rx) = flume::bounded::<()>(1);
        let raw_dropped = Arc::new(AtomicU64::new(0));
        let queue_stats = frames_tx.stats();
        let stop_timeout = cfg.timings.stop_timeout;
        let backend = self.backend.clone();
        let actor_tx = msg_tx.clone();
        let actor_dropped = raw_dropped.clone();
        let spawned = std::thread::Builder::new()
            .name("rhema-capture".into())
            .spawn(move || {
                let _done = DoneGuard {
                    busy,
                    done: done_tx,
                };
                let mut actor = Actor::new(
                    backend,
                    cfg,
                    actor_tx,
                    msg_rx,
                    frames_tx,
                    events_tx,
                    actor_dropped,
                );
                match actor.open_initial() {
                    Ok(device) => {
                        let _ = init_tx.send(Ok(device));
                        actor.run();
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                    }
                }
            });
        let thread = match spawned {
            Ok(t) => t,
            Err(e) => {
                self.busy.store(false, Ordering::Release);
                return Err(CaptureError::Spawn(e.to_string()));
            }
        };
        match init_rx.recv() {
            Ok(Ok(device)) => Ok(CaptureHandle {
                msg_tx,
                frames: frames_rx,
                events: events_rx,
                thread: Some(thread),
                done: done_rx,
                device,
                queue_stats,
                raw_dropped,
                stop_timeout,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(CaptureError::Spawn(
                    "capture thread ended during start".into(),
                ))
            }
        }
    }
}

/// Clears the busy flag and signals completion when the thread exits, even on panic.
struct DoneGuard {
    busy: Arc<AtomicBool>,
    done: flume::Sender<()>,
}

impl Drop for DoneGuard {
    fn drop(&mut self) {
        self.busy.store(false, Ordering::Release);
        let _ = self.done.try_send(());
    }
}

/// A running capture. Dropping it stops the capture (best effort).
pub struct CaptureHandle {
    msg_tx: flume::Sender<Msg>,
    frames: flume::Receiver<Frame>,
    events: flume::Receiver<CaptureEvent>,
    thread: Option<JoinHandle<()>>,
    done: flume::Receiver<()>,
    device: DeviceInfo,
    queue_stats: Arc<QueueStats>,
    raw_dropped: Arc<AtomicU64>,
    stop_timeout: Duration,
}

impl CaptureHandle {
    /// 16 kHz mono 20 ms frames. Meant for one consumer (the provider or the Test mic view);
    /// transcription adopts a running test by taking this receiver (STT-17).
    pub fn frames(&self) -> flume::Receiver<Frame> {
        self.frames.clone()
    }

    /// Meter readings, notices and lifecycle events.
    pub fn events(&self) -> flume::Receiver<CaptureEvent> {
        self.events.clone()
    }

    /// The device capture started on.
    pub fn started_on(&self) -> &DeviceInfo {
        &self.device
    }

    /// Frames sent to the consumer and frames dropped (queue full or OS buffers lost).
    pub fn frame_counts(&self) -> (u64, u64) {
        (
            self.queue_stats.sent(),
            self.queue_stats.dropped() + self.raw_dropped.load(Ordering::Relaxed),
        )
    }

    /// Never blocks the caller (UI thread or tokio worker): a full queue drops the command
    /// with a log line.
    fn command(&self, msg: Msg) {
        if self.msg_tx.try_send(msg).is_err() {
            tracing::error!(target: "audio", "capture command dropped: queue full");
        }
    }

    pub fn set_gain_db(&self, db: f32) {
        self.command(Msg::SetGain(db));
    }

    pub fn set_channel_mode(&self, mode: ChannelMode) {
        self.command(Msg::SetChannelMode(mode));
    }

    /// Transcription started/stopped on this capture (enables the "very quiet" warning, and a
    /// Test mic adopted by transcription no longer auto-stops).
    pub fn set_transcribing(&self, on: bool) {
        self.command(Msg::SetTranscribing(on));
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Stops the stream and joins the thread within the stop timeout (STT-06). Idempotent via
    /// consumption; dropping the handle does the same.
    pub fn stop(mut self) -> Result<(), CaptureError> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<(), CaptureError> {
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        // One budget for the whole stop (STT-06): enqueue the command, then wait for the thread.
        let deadline = std::time::Instant::now() + self.stop_timeout;
        let _ = self.msg_tx.send_deadline(Msg::Stop, deadline);
        match self.done.recv_deadline(deadline) {
            Ok(()) | Err(flume::RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
                Ok(())
            }
            Err(flume::RecvTimeoutError::Timeout) => {
                tracing::error!(target: "audio", "capture thread did not stop within {:?}; abandoned", self.stop_timeout);
                Err(CaptureError::StopTimeout(self.stop_timeout))
            }
        }
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

struct Active {
    info: DeviceInfo,
    _stream: Box<dyn std::any::Any>,
    format: StreamFormat,
    generation: u64,
    opened_at: Instant,
    last_data: Option<Instant>,
}

/// A lost-device episode: the device is retried until `since + open_retry`, then fallback.
struct Lost {
    since: Instant,
    target: DeviceInfo,
    next_attempt: Instant,
}

struct Actor<B: Backend> {
    backend: Arc<B>,
    cfg: CaptureConfig,
    tx: flume::Sender<Msg>,
    rx: flume::Receiver<Msg>,
    frames: FrameSender,
    events: flume::Sender<CaptureEvent>,
    raw_dropped: Arc<AtomicU64>,
    generation: u64,
    active: Option<Active>,
    /// The device that failed and is being retried/replaced.
    lost: Option<Lost>,
    /// Name of the device the operator selected (for banners).
    selected_name: Option<String>,
    on_fallback: bool,
    next_probe: Instant,
    rebuild_step: usize,
    rebuilds: u64,
    pipeline: Option<Pipeline>,
    channel_mode: ChannelMode,
    gain_db: f32,
    meter: LevelMeter,
    quiet: QuietDetector,
    next_seq: u64,
    started_at: Instant,
    behind_at: Instant,
    behind_base: (u64, u64),
    behind_on: bool,
    scratch: Vec<Frame>,
}

impl<B: Backend> Actor<B> {
    fn new(
        backend: Arc<B>,
        cfg: CaptureConfig,
        tx: flume::Sender<Msg>,
        rx: flume::Receiver<Msg>,
        frames: FrameSender,
        events: flume::Sender<CaptureEvent>,
        raw_dropped: Arc<AtomicU64>,
    ) -> Self {
        let now = Instant::now();
        Self {
            channel_mode: cfg.channel_mode,
            gain_db: cfg.gain_db,
            quiet: QuietDetector::new(cfg.transcribing),
            selected_name: cfg.selected.as_ref().map(|k| k.name.clone()),
            behind_at: now + cfg.timings.behind_window,
            next_probe: now + cfg.timings.probe_every,
            backend,
            cfg,
            tx,
            rx,
            frames,
            events,
            raw_dropped,
            generation: 0,
            active: None,
            lost: None,
            on_fallback: false,
            rebuild_step: 0,
            rebuilds: 0,
            pipeline: None,
            meter: LevelMeter::new(),
            next_seq: 0,
            started_at: now,
            behind_base: (0, 0),
            behind_on: false,
            scratch: Vec::new(),
        }
    }

    fn emit(&self, event: CaptureEvent) {
        // Meter readings are lossy and may only fill half the queue, so a stalled consumer
        // still receives notices and lifecycle events when it catches up.
        if matches!(event, CaptureEvent::Level(_)) && self.events.len() >= EVENT_CAPACITY / 2 {
            return;
        }
        if let Err(flume::TrySendError::Full(e)) = self.events.try_send(event)
            && !matches!(e, CaptureEvent::Level(_))
        {
            tracing::warn!(target: "audio", "capture event dropped (consumer behind): {e:?}");
        }
    }

    fn notice(&self, n: AudioNotice) {
        tracing::info!(target: "audio", "notice: {n:?}");
        self.emit(CaptureEvent::Notice(n));
    }

    /// The device the operator wants right now, from a fresh device list.
    fn resolve_selected<'a>(&self, devices: &'a [DeviceInfo]) -> (Option<&'a DeviceInfo>, bool) {
        match &self.cfg.selected {
            Some(saved) => match match_saved(saved, devices) {
                SelectionMatch::ByKey(d) => (Some(d), false),
                SelectionMatch::ByName(d) => (Some(d), true),
                SelectionMatch::NotFound { .. } => (None, false),
            },
            None => (devices.iter().find(|d| d.is_default), false),
        }
    }

    fn open(&mut self, info: &DeviceInfo) -> Result<Active, OpenError> {
        self.generation += 1;
        let sink = RawSink::new(self.generation, self.tx.clone(), self.raw_dropped.clone());
        let OpenedStream { format, guard } = self.backend.open(&info.key, sink)?;
        tracing::info!(target: "audio", "opened {} ({} Hz, {} ch)", info.name(), format.rate, format.channels);
        Ok(Active {
            info: info.clone(),
            _stream: guard,
            format,
            generation: self.generation,
            opened_at: Instant::now(),
            last_data: None,
        })
    }

    /// Makes `active` current, rebuilding the pipeline if the format changed.
    fn activate(&mut self, active: Active) -> Result<(), OpenError> {
        let same = self.pipeline.as_ref().is_some_and(|p| {
            p.rate() == active.format.rate && p.channels() == active.format.channels
        });
        if !same {
            let p = Pipeline::new(
                active.format.rate,
                active.format.channels,
                self.channel_mode,
                self.gain_db,
            )
            .map_err(|e| OpenError::Unsupported(format!("{e} on {}", active.info.name())))?;
            self.pipeline = Some(p);
        }
        self.emit(CaptureEvent::SourceActive {
            device: active.info.clone(),
        });
        self.active = Some(active);
        Ok(())
    }

    fn try_open(&mut self, info: &DeviceInfo) -> Result<(), OpenError> {
        let active = self.open(info)?;
        self.activate(active)
    }

    /// STT-02/04: open the selected device, retrying for `open_retry`, then fall back.
    fn open_initial(&mut self) -> Result<DeviceInfo, CaptureError> {
        let deadline = Instant::now() + self.cfg.timings.open_retry;
        let mut last_err;
        let mut target_info: Option<DeviceInfo> = None;
        let mut devices;
        loop {
            devices = self.backend.devices()?;
            let (target, by_name) = self.resolve_selected(&devices);
            if let Some(t) = target.cloned() {
                if self.selected_name.is_none() {
                    self.selected_name = Some(t.name().to_owned());
                }
                match self.try_open(&t) {
                    Ok(()) => {
                        if by_name {
                            self.notice(AudioNotice::NameMatched {
                                device: t.name().to_owned(),
                            });
                        }
                        return Ok(t);
                    }
                    Err(e) => {
                        tracing::warn!(target: "audio", "could not open {}: {e}", t.name());
                        last_err = e;
                    }
                }
                target_info = Some(t);
            } else {
                last_err = OpenError::Missing;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(self.cfg.timings.open_retry_interval);
        }
        let wanted = self
            .selected_name
            .clone()
            .unwrap_or_else(|| "Default input".to_owned());
        let exclude = target_info
            .as_ref()
            .map(|t| t.key.clone())
            .or_else(|| self.cfg.selected.clone());
        let candidates: Vec<DeviceInfo> = fallback_order(
            &devices,
            &self.cfg.fallback,
            &self.cfg.loopback_patterns,
            exclude.as_ref(),
        )
        .into_iter()
        .cloned()
        .collect();
        if !self.cfg.auto_switch {
            return Err(CaptureError::DeviceUnavailable {
                device: wanted,
                reason: last_err,
                suggestion: candidates.into_iter().next().map(Box::new),
            });
        }
        let reason = reason_of(&last_err, SwitchReason::Missing);
        for c in candidates {
            match self.try_open(&c) {
                Ok(()) => {
                    self.on_fallback = true;
                    self.next_probe = Instant::now() + self.cfg.timings.probe_every;
                    self.notice(AudioNotice::Switched {
                        from: wanted,
                        to: c.name().to_owned(),
                        reason,
                    });
                    return Ok(c);
                }
                Err(e) => tracing::warn!(target: "audio", "fallback {} failed: {e}", c.name()),
            }
        }
        Err(CaptureError::NoInputDevice)
    }

    fn run(&mut self) {
        let reason = loop {
            match self.rx.recv_timeout(self.cfg.timings.tick) {
                Ok(Msg::Stop) => break StopReason::Requested,
                Ok(Msg::SetGain(db)) => {
                    self.gain_db = db;
                    if let Some(p) = &mut self.pipeline {
                        p.set_gain_db(db);
                    }
                }
                Ok(Msg::SetChannelMode(m)) => {
                    self.channel_mode = m;
                    if let Some(p) = &mut self.pipeline {
                        p.set_channel_mode(m);
                    }
                }
                Ok(Msg::SetTranscribing(on)) => {
                    if on {
                        self.cfg.auto_stop = None;
                    }
                    if let Some(change) = self.quiet.set_transcribing(on) {
                        self.quiet_change(change);
                    }
                }
                Ok(Msg::Stream(StreamMsg::Data {
                    generation,
                    samples,
                })) => self.data(generation, &samples),
                Ok(Msg::Stream(StreamMsg::Error { generation, detail })) => {
                    if self
                        .active
                        .as_ref()
                        .is_some_and(|a| a.generation == generation)
                    {
                        self.stall(detail);
                    }
                }
                Err(flume::RecvTimeoutError::Timeout) => {}
                Err(flume::RecvTimeoutError::Disconnected) => break StopReason::Requested,
            }
            let now = Instant::now();
            if self
                .cfg
                .auto_stop
                .is_some_and(|d| now.saturating_duration_since(self.started_at) >= d)
            {
                break StopReason::AutoStop;
            }
            self.housekeeping(now);
        };
        self.active = None; // drop the OS stream on this thread
        self.emit(CaptureEvent::Level(MeterReading::NoSignal));
        self.emit(CaptureEvent::Stopped(reason));
    }

    fn data(&mut self, generation: u64, samples: &[f32]) {
        let now = Instant::now();
        let Some(active) = self.active.as_mut() else {
            return;
        };
        if active.generation != generation {
            return; // late buffer from a dropped stream
        }
        active.last_data = Some(now);
        if self.lost.take().is_some() {
            self.rebuild_step = 0;
        }
        let Some(pipeline) = self.pipeline.as_mut() else {
            return;
        };
        self.scratch.clear();
        pipeline.push(samples, &mut self.scratch);
        let frames = std::mem::take(&mut self.scratch);
        for mut frame in frames.iter().copied() {
            frame.seq = self.next_seq;
            self.next_seq += 1;
            self.meter.push(&frame, now);
            for change in self.quiet.push(&frame) {
                self.quiet_change(change);
            }
            self.frames.send(frame);
        }
        self.scratch = frames;
    }

    fn device_name(&self) -> String {
        self.active
            .as_ref()
            .map(|a| a.info.name().to_owned())
            .unwrap_or_default()
    }

    fn quiet_change(&self, change: QuietChange) {
        let device = self.device_name();
        match change {
            QuietChange::SendingSilence(true) => {
                self.notice(AudioNotice::SendingSilence { device })
            }
            QuietChange::SendingSilence(false) => {
                self.emit(CaptureEvent::NoticeCleared(NoticeKind::SendingSilence))
            }
            QuietChange::TooQuiet(true) => self.notice(AudioNotice::TooQuiet { device }),
            QuietChange::TooQuiet(false) => {
                self.emit(CaptureEvent::NoticeCleared(NoticeKind::TooQuiet))
            }
        }
    }

    /// Clears quiet warnings when the source changes.
    fn reset_quiet(&mut self) {
        if self.quiet.sending_silence() {
            self.emit(CaptureEvent::NoticeCleared(NoticeKind::SendingSilence));
        }
        if self.quiet.too_quiet() {
            self.emit(CaptureEvent::NoticeCleared(NoticeKind::TooQuiet));
        }
        self.quiet.reset();
    }

    /// STT-05/07: the active stream errored or went quiet. Drop it and schedule a rebuild.
    fn stall(&mut self, detail: String) {
        let Some(active) = self.active.take() else {
            return;
        };
        let now = Instant::now();
        let name = active.info.name().to_owned();
        tracing::warn!(target: "audio", "{name} lost: {detail}");
        self.emit(CaptureEvent::SourceLost {
            device: name,
            detail,
        });
        self.meter.reset();
        self.reset_quiet();
        // A stream that never delivered (paused device, or one that errors right after opening)
        // is rebuilt with backoff so it does not churn.
        let delay = if active.last_data.is_none() {
            let b = &self.cfg.timings.rebuild_backoff;
            let d = b
                .get(self.rebuild_step)
                .or(b.last())
                .copied()
                .unwrap_or_default();
            self.rebuild_step += 1;
            d
        } else {
            Duration::ZERO
        };
        let since = match &self.lost {
            Some(l) if l.target.key.same_device(&active.info.key) => l.since,
            _ => now,
        };
        self.lost = Some(Lost {
            since,
            target: active.info,
            next_attempt: now + delay,
        });
        drop(active._stream);
    }

    fn housekeeping(&mut self, now: Instant) {
        // Watchdog: no frames for `no_frames` (STT-07).
        if let Some(a) = &self.active {
            let last = a.last_data.unwrap_or(a.opened_at);
            if now.saturating_duration_since(last) >= self.cfg.timings.no_frames {
                let d = format!("no audio for {} ms", self.cfg.timings.no_frames.as_millis());
                self.stall(d);
            }
        }
        if self.active.is_none() {
            self.recover(now);
        } else if self.on_fallback && now >= self.next_probe {
            self.next_probe = now + self.cfg.timings.probe_every;
            self.probe_selected();
        }
        let following = self.pipeline.as_ref().and_then(Pipeline::following);
        if let Some(r) = self.meter.poll(now, following) {
            self.emit(CaptureEvent::Level(r));
        }
        if now >= self.behind_at {
            self.behind_at = now + self.cfg.timings.behind_window;
            self.check_behind();
        }
    }

    /// Rebuild the lost device; after `open_retry` without success, fall back (STT-05).
    fn recover(&mut self, now: Instant) {
        let Some(lost) = &self.lost else { return };
        if now < lost.next_attempt {
            return;
        }
        let target = lost.target.clone();
        let since = lost.since;
        let devices = match self.backend.devices() {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(target: "audio", "{e}");
                Vec::new()
            }
        };
        // The device may have come back under a new id with the same name.
        let current = match match_saved(&target.key, &devices) {
            SelectionMatch::ByKey(d) | SelectionMatch::ByName(d) => Some(d.clone()),
            SelectionMatch::NotFound { .. } => None,
        };
        let mut last_reason = if current.is_some() {
            SwitchReason::Lost
        } else {
            SwitchReason::Missing
        };
        let timed_out = self.cfg.auto_switch
            && now.saturating_duration_since(since) >= self.cfg.timings.open_retry;
        // STT-05: after `open_retry` without frames, switch even if the device still opens.
        if timed_out && self.fall_back(now, &devices, &target, last_reason) {
            return;
        }
        if let Some(dev) = current {
            match self.open(&dev) {
                Ok(active) => {
                    self.rebuilds += 1;
                    tracing::info!(target: "audio", "rebuilt stream on {} (total {})", dev.name(), self.rebuilds);
                    self.emit(CaptureEvent::Rebuilt {
                        total: self.rebuilds,
                    });
                    match self.activate(active) {
                        Ok(()) => return,
                        Err(e) => tracing::warn!(target: "audio", "{e}"),
                    }
                }
                Err(e) => {
                    last_reason = reason_of(&e, SwitchReason::Lost);
                    tracing::debug!(target: "audio", "reopen {} failed: {e}", dev.name());
                }
            }
        }
        if let Some(l) = &mut self.lost {
            l.next_attempt = now + self.cfg.timings.open_retry_interval;
        }
        if timed_out {
            self.fall_back(now, &devices, &target, last_reason);
        }
    }

    /// Opens the first working fallback for `target`; true if capture moved.
    fn fall_back(
        &mut self,
        now: Instant,
        devices: &[DeviceInfo],
        target: &DeviceInfo,
        last_reason: SwitchReason,
    ) -> bool {
        let candidates: Vec<DeviceInfo> = fallback_order(
            devices,
            &self.cfg.fallback,
            &self.cfg.loopback_patterns,
            Some(&target.key),
        )
        .into_iter()
        .cloned()
        .collect();
        for c in candidates {
            if self.try_open(&c).is_ok() {
                let reason = if last_reason == SwitchReason::Busy {
                    SwitchReason::Busy
                } else {
                    SwitchReason::Lost
                };
                self.lost = None;
                self.rebuild_step = 0;
                let (selected, _) = self.resolve_selected(devices);
                let is_selected = selected.is_some_and(|s| s.key.same_device(&c.key));
                if is_selected {
                    self.on_fallback = false;
                    self.notice(AudioNotice::Returned {
                        device: c.name().to_owned(),
                    });
                    self.emit(CaptureEvent::NoticeCleared(NoticeKind::Switched));
                } else {
                    self.on_fallback = true;
                    self.next_probe = now + self.cfg.timings.probe_every;
                    self.notice(AudioNotice::Switched {
                        from: target.name().to_owned(),
                        to: c.name().to_owned(),
                        reason,
                    });
                }
                return true;
            }
        }
        false
    }

    /// While on a fallback, switch back as soon as the selected device opens (STT-05).
    fn probe_selected(&mut self) {
        let devices = match self.backend.devices() {
            Ok(d) => d,
            Err(_) => return,
        };
        let (Some(selected), _) = self.resolve_selected(&devices) else {
            return;
        };
        let selected = selected.clone();
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.info.key.same_device(&selected.key))
        {
            self.on_fallback = false;
            return;
        }
        match self.open(&selected) {
            Ok(active) => {
                // `activate` replaces (and so drops, on this thread) the fallback stream only
                // once the new pipeline is built; on failure the fallback keeps running.
                if let Err(e) = self.activate(active) {
                    tracing::warn!(target: "audio", "{e}");
                    return;
                }
                self.reset_quiet();
                self.meter.reset();
                self.on_fallback = false;
                self.notice(AudioNotice::Returned {
                    device: selected.name().to_owned(),
                });
                self.emit(CaptureEvent::NoticeCleared(NoticeKind::Switched));
            }
            Err(e) => tracing::debug!(target: "audio", "selected device still unavailable: {e}"),
        }
    }

    /// STT-16: more than 1 % dropped over the window → "Audio is falling behind".
    fn check_behind(&mut self) {
        let stats = self.frames.stats();
        let sent = stats.sent();
        let dropped = stats.dropped() + self.raw_dropped.load(Ordering::Relaxed);
        let (s0, d0) = self.behind_base;
        self.behind_base = (sent, dropped);
        let ds = sent.saturating_sub(s0);
        let dd = dropped.saturating_sub(d0);
        let total = ds + dd;
        let pct = if total == 0 {
            0.0
        } else {
            dd as f32 * 100.0 / total as f32
        };
        if pct > 1.0 {
            tracing::warn!(target: "audio", "audio falling behind: {dd} of {total} frames dropped in the last window");
            self.behind_on = true;
            self.notice(AudioNotice::FallingBehind { drop_pct: pct });
        } else if self.behind_on {
            self.behind_on = false;
            self.emit(CaptureEvent::NoticeCleared(NoticeKind::FallingBehind));
        }
    }
}

fn reason_of(e: &OpenError, otherwise: SwitchReason) -> SwitchReason {
    match e {
        OpenError::Busy => SwitchReason::Busy,
        OpenError::Missing => SwitchReason::Missing,
        _ => otherwise,
    }
}

#[cfg(test)]
mod tests;
