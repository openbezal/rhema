//! The listening thread: one microphone and one transcription run at a time.
//!
//! Runs are strictly one after another. Stop cancels a run's token at once; the run then closes the
//! microphone, lets the last words arrive (at most a few seconds) and is gone before the next one
//! opens anything. A start whose token is cancelled while it waits its turn never opens anything.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rhema_audio::{Backend, CaptureConfig, CaptureError, CaptureEvent, CaptureHandle, Capturer, MeterReading, StopReason};
use rhema_core::{Input, Segment, SessionRev};
use rhema_detect::keyterms::{DEEPGRAM_CAP, keyterms};
use rhema_stt::{RunToken, SttEvent, SttProvider, SttRunConfig, SttStatus, Tagged};
use rhema_ui::apply;
use rhema_ui::listening::Meter;
use rhema_ui::settings::MicOptions;
use tokio::sync::watch;

use super::mic::{self, Side};
use super::{Deps, Desk, desk, detect, key::KeySource, wording};

/// While there is no microphone, look for one this often.
const LOOK_AGAIN: Duration = Duration::from_secs(3);
/// Transcription events waiting to be passed on.
const EVENTS: usize = 256;
/// The longest a run may take to end after Stop; providers finish well inside it.
const FINISH: Duration = Duration::from_secs(8);

pub enum Command {
    /// Tell the desk whether listening could start.
    Check,
    Start(Start),
}

pub struct Start {
    pub token: RunToken,
    pub session: SessionRev,
    pub meter: Meter,
    /// The lowest utterance number the session's transcript has not used.
    pub first_utterance: u64,
}

/// The ways to reach the engine from the UI thread.
pub struct Ends {
    pub commands: flume::Sender<Command>,
    pub settings: flume::Sender<Side>,
    pub mic: watch::Sender<MicOptions>,
}

pub fn spawn<B: Backend>(deps: Deps<B>, desk: Desk, detect: flume::Sender<detect::Work>) -> Ends {
    let (tx, rx) = flume::bounded(64);
    let (settings, asked) = flume::bounded(64);
    let (mic, options) = watch::channel(MicOptions::default());
    let engine = Arc::new(Engine {
        capturer: Capturer::new(deps.backend),
        capture: deps.capture,
        provider: deps.provider,
        key: deps.key,
        desk,
        detect,
        options,
        mic_free: tokio::sync::Mutex::new(()),
        utterance: AtomicU64::new(0),
    });
    let spawned = std::thread::Builder::new()
        .name("rhema-listen".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .thread_name("rhema-listen-io")
                .thread_keep_alive(Duration::from_secs(1))
                .build();
            match rt {
                Ok(rt) => rt.block_on(async {
                    tokio::spawn(engine.clone().serve_settings(asked));
                    let provider = engine.provider.clone();
                    tokio::spawn(async move { provider.prepare().await });
                    engine.serve(&rx).await;
                }),
                Err(e) => tracing::error!(target: "listen", "could not start: {e}"),
            }
        });
    if let Err(e) = spawned {
        tracing::error!(target: "listen", "could not start: {e}");
    }
    Ends {
        commands: tx,
        settings,
        mic,
    }
}

pub struct Engine<B: Backend> {
    pub capturer: Capturer<B>,
    /// What the operator cannot choose; [`mic::capture`] adds the rest.
    pub capture: CaptureConfig,
    pub options: watch::Receiver<MicOptions>,
    /// Held by whoever has the microphone open: a run or a level test.
    pub mic_free: tokio::sync::Mutex<()>,
    pub provider: Arc<dyn SttProvider>,
    pub key: KeySource,
    pub desk: Desk,
    detect: flume::Sender<detect::Work>,
    /// Number of the sentence being heard. Never reused in a session, across runs either.
    utterance: AtomicU64,
}

impl<B: Backend> Engine<B> {
    async fn serve(self: Arc<Self>, commands: &flume::Receiver<Command>) {
        let mut mic_missing = false;
        loop {
            let next = tokio::select! {
                c = commands.recv_async() => c,
                () = tokio::time::sleep(LOOK_AGAIN), if mic_missing => Ok(Command::Check),
            };
            let start = match next {
                Ok(Command::Start(start)) => start,
                Ok(Command::Check) => {
                    mic_missing = self.clone().check().await;
                    continue;
                }
                Err(_) => return,
            };
            let run = start.token.run;
            // A task of its own, so a panic ends the run and not the service.
            let why = match tokio::spawn(self.clone().listen(start)).await {
                Ok(why) => why,
                Err(e) => {
                    tracing::error!(target: "listen", "run {} failed: {e}", run.0);
                    Some(wording::ENDED.to_owned())
                }
            };
            let no_mic = why.as_deref() == Some(wording::NO_MIC);
            self.desk.update(move |s, _| desk::ended(s, run, why));
            if no_mic {
                mic_missing = self.clone().check().await;
            }
        }
    }

    /// Reports why listening cannot start, if it cannot. True when only a microphone is missing.
    async fn check(self: Arc<Self>) -> bool {
        let engine = self.clone();
        let devices = tokio::task::spawn_blocking(move || engine.capturer.devices()).await;
        // A list that cannot be read is no reason to refuse: starting will tell.
        let mic_missing = matches!(devices, Ok(Ok(d)) if d.is_empty());
        let key_missing = (self.key)().is_none();
        let why = match (key_missing, mic_missing) {
            (true, _) => Some(wording::NO_KEY),
            (false, true) => Some(wording::NO_MIC),
            (false, false) => None,
        };
        self.desk.update_if(move |s, _| {
            let changed = s.core.listen_blocked.as_deref() != why;
            if changed {
                apply(s, Input::ListenBlocked(why.map(str::to_owned)));
            }
            changed
        });
        mic_missing
    }

    /// One run, start to finish. Returns the reason if it ended without being asked to. When this
    /// returns, its microphone, connection and tasks are gone.
    async fn listen(self: Arc<Self>, start: Start) -> Option<String> {
        let token = &start.token;
        if token.is_cancelled() {
            return None;
        }
        self.utterance
            .fetch_max(start.first_utterance, Ordering::Relaxed);
        // A level test was told to stop when listening was asked for; it is closing.
        let _mine = self.mic_free.lock().await;
        let capture = match self.clone().open_mic().await {
            Ok(c) => c,
            Err(_) if token.is_cancelled() => return None,
            Err(e) => {
                tracing::warn!(target: "listen", "no microphone: {e}");
                return Some(wording::capture_error(&e));
            }
        };
        let why = self.transcribe(&start, capture).await;
        start.meter.set(0.0);
        why
    }

    async fn open_mic(self: Arc<Self>) -> Result<CaptureHandle, CaptureError> {
        let cfg = CaptureConfig {
            transcribing: true,
            ..mic::capture(&self.capture, &self.options.borrow())
        };
        // Can take seconds while a busy microphone is retried.
        tokio::task::spawn_blocking(move || self.capturer.start(cfg))
            .await
            .unwrap_or_else(|e| Err(CaptureError::Spawn(e.to_string())))
    }

    /// `None` when the operator stopped it.
    async fn transcribe(&self, start: &Start, capture: CaptureHandle) -> Option<String> {
        let token = &start.token;
        let mut cfg = SttRunConfig::new(start.session, (self.key)());
        cfg.language = self.options.borrow().language.into();
        // The names of the Bible's books are English; in another language they would mislead.
        if matches!(cfg.language.as_str(), "en" | "multi") {
            cfg.keyterms = keyterms(DEEPGRAM_CAP);
        }
        let (tx, events) = flume::bounded(EVENTS);
        let mic = capture.events();
        let mut starting = self.provider.start(cfg, capture.frames(), tx, token.clone());
        let mut run = None;
        let mut connecting = true;
        let mut why = None;
        let mut options = self.options.clone();
        // Whatever changed while the microphone was opening is in this first look.
        apply_options(&capture, &options.borrow_and_update());
        loop {
            tokio::select! {
                biased;
                // Once nothing can send any more, the run is over; the last status says why.
                e = events.recv_async() => match e {
                    Ok(e) => self.pass_on(start, e, &mut why),
                    Err(_) => break,
                },
                r = &mut starting, if connecting => {
                    connecting = false;
                    match r {
                        Ok(handle) => run = Some(handle),
                        Err(e) => {
                            tracing::info!(target: "listen", "did not start: {e}");
                            break;
                        }
                    }
                }
                e = mic.recv_async() => match e {
                    Ok(CaptureEvent::Stopped(StopReason::AutoStop)) | Err(_) => {
                        why = Some(wording::MIC_ENDED.to_owned());
                        break;
                    }
                    Ok(e) => self.microphone(start, e),
                },
                Ok(()) = options.changed() => apply_options(&capture, &options.borrow_and_update()),
                () = token.cancelled() => break,
            }
        }
        let asked = token.is_cancelled();
        token.cancel();
        // The microphone closes first: Stop means stop, even while the last words are on their way.
        close_mic(capture).await;
        let finish = async {
            if connecting {
                // A cancelled start returns only once its connection is gone.
                run = starting.await.ok();
            }
            if let Some(run) = run {
                run.stop().await;
            }
        };
        let finish = tokio::time::timeout(FINISH, finish);
        tokio::pin!(finish);
        loop {
            tokio::select! {
                r = &mut finish => {
                    if r.is_err() {
                        tracing::error!(target: "listen", "run {} did not finish in {FINISH:?}; dropped", token.run.0);
                    }
                    break;
                }
                Ok(e) = events.recv_async() => self.pass_on(start, e, &mut why),
            }
        }
        for e in events.try_iter() {
            self.pass_on(start, e, &mut why);
        }
        if asked { None } else { why.or_else(|| Some(wording::ENDED.into())) }
    }

    fn pass_on(&self, start: &Start, e: Tagged<SttEvent>, why: &mut Option<String>) {
        let (run, session) = (e.run, e.session_rev);
        let (text, is_final, start_ms, end_ms, replayed) = match e.event {
            SttEvent::Partial { text, audio_start_ms, audio_end_ms, replayed, .. } => {
                (text, false, audio_start_ms, audio_end_ms, replayed)
            }
            SttEvent::Final { text, audio_start_ms, audio_end_ms, replayed, .. } => {
                (text, true, audio_start_ms, audio_end_ms, replayed)
            }
            SttEvent::Status(st) => {
                if let SttStatus::Failed(f) = &st {
                    tracing::warn!(target: "listen", "transcription failed: {f}");
                    *why = Some(wording::failure(f));
                }
                if !start.token.is_cancelled() {
                    self.desk.update(move |s, _| desk::status(s, run, st));
                }
                return;
            }
            SttEvent::UtteranceEnd { .. } | SttEvent::SpeechStarted { .. } => return,
        };
        if text.trim().is_empty() {
            return;
        }
        let utterance = self.utterance.fetch_add(u64::from(is_final), Ordering::Relaxed);
        let segment = Segment { utterance, text: text.into(), start_ms, end_ms, replayed };
        let detector = self.detect.clone();
        self.desk.update(move |s, _| desk::heard(s, run, session, segment, is_final, &detector));
    }

    fn microphone(&self, start: &Start, e: CaptureEvent) {
        if start.token.is_cancelled() {
            return;
        }
        let run = start.token.run;
        match e {
            CaptureEvent::Level(MeterReading::Level(l)) => start.meter.set(loudness(l.rms_dbfs)),
            CaptureEvent::Level(MeterReading::NoSignal) => start.meter.set(0.0),
            CaptureEvent::Notice(n) => self.desk.update(move |s, _| desk::notice(s, run, &n)),
            CaptureEvent::NoticeCleared(k) => self.desk.update(move |s, _| desk::notice_cleared(s, run, k)),
            CaptureEvent::SourceLost { device, detail } => {
                tracing::warn!(target: "listen", "{device} stopped: {detail}");
                self.desk.update(move |s, _| desk::mic_lost(s, run, Some(&device)));
            }
            CaptureEvent::SourceActive { .. } => self.desk.update(move |s, _| desk::mic_lost(s, run, None)),
            CaptureEvent::Rebuilt { .. } | CaptureEvent::Stopped(_) => {}
        }
    }
}

/// Volume and channel change while listening; another microphone waits for the next start.
pub fn apply_options(capture: &CaptureHandle, m: &MicOptions) {
    capture.set_gain_db(mic::gain_db(m));
    capture.set_channel_mode(mic::channel_mode(m));
}

pub async fn close_mic(capture: CaptureHandle) {
    match tokio::task::spawn_blocking(move || capture.stop()).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::error!(target: "listen", "closing the microphone: {e}"),
        Err(e) => tracing::error!(target: "listen", "closing the microphone: {e}"),
    }
}

/// Meter position for a level: −60 dBFS is empty, −12 is full, so ordinary speech reaches the middle.
pub fn loudness(dbfs: f32) -> f32 {
    ((dbfs + 60.0) / 48.0).clamp(0.0, 1.0)
}
