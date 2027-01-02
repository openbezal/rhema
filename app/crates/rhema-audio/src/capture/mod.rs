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

mod actor;
mod recovery;

use actor::Actor;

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
    /// Frames buffered for the consumer before the oldest is dropped. Long enough for a slow
    /// connection, so what is said right after Start is not lost (STT-16).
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
            frame_capacity: 15_000 / crate::FRAME_MS as usize,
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

#[cfg(test)]
mod tests;
