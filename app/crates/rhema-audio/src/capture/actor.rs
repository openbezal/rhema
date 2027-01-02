//! The capture thread: opening the device, reading frames, meters and warnings.

use super::recovery::reason_of;
use super::*;

pub(super) struct Active {
    pub(super) info: DeviceInfo,
    pub(super) _stream: Box<dyn std::any::Any>,
    pub(super) format: StreamFormat,
    pub(super) generation: u64,
    pub(super) opened_at: Instant,
    pub(super) last_data: Option<Instant>,
}

/// A lost-device episode: the device is retried until `since + open_retry`, then fallback.
pub(super) struct Lost {
    pub(super) since: Instant,
    pub(super) target: DeviceInfo,
    pub(super) next_attempt: Instant,
}

pub(super) struct Actor<B: Backend> {
    pub(super) backend: Arc<B>,
    pub(super) cfg: CaptureConfig,
    pub(super) tx: flume::Sender<Msg>,
    pub(super) rx: flume::Receiver<Msg>,
    pub(super) frames: FrameSender,
    pub(super) events: flume::Sender<CaptureEvent>,
    pub(super) raw_dropped: Arc<AtomicU64>,
    pub(super) generation: u64,
    pub(super) active: Option<Active>,
    /// The device that failed and is being retried/replaced.
    pub(super) lost: Option<Lost>,
    /// Name of the device the operator selected (for banners).
    pub(super) selected_name: Option<String>,
    pub(super) on_fallback: bool,
    pub(super) next_probe: Instant,
    pub(super) rebuild_step: usize,
    pub(super) rebuilds: u64,
    pub(super) pipeline: Option<Pipeline>,
    pub(super) channel_mode: ChannelMode,
    pub(super) gain_db: f32,
    pub(super) meter: LevelMeter,
    pub(super) quiet: QuietDetector,
    pub(super) next_seq: u64,
    pub(super) started_at: Instant,
    pub(super) behind_at: Instant,
    pub(super) behind_base: (u64, u64),
    pub(super) behind_on: bool,
    pub(super) scratch: Vec<Frame>,
    pub(super) glitches: Glitches,
}

/// Moments of sound the OS missed, logged without filling the log when there are many.
#[derive(Default)]
pub(super) struct Glitches {
    pub(super) total: u64,
    logged_at: Option<Instant>,
}

impl Glitches {
    const LOG_EVERY: Duration = Duration::from_secs(30);

    fn note(&mut self, now: Instant, device: &str, detail: &str) {
        self.total += 1;
        if self.logged_at.is_none_or(|t| now.saturating_duration_since(t) >= Self::LOG_EVERY) {
            self.logged_at = Some(now);
            tracing::warn!(target: "audio", "{device} missed a moment of sound and carries on ({} so far): {detail}", self.total);
        }
    }
}

impl<B: Backend> Actor<B> {
    pub(super) fn new(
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
            glitches: Glitches::default(),
        }
    }

    pub(super) fn emit(&self, event: CaptureEvent) {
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

    pub(super) fn notice(&self, n: AudioNotice) {
        tracing::info!(target: "audio", "notice: {n:?}");
        self.emit(CaptureEvent::Notice(n));
    }

    /// The device the operator wants right now, from a fresh device list.
    pub(super) fn resolve_selected<'a>(
        &self,
        devices: &'a [DeviceInfo],
    ) -> (Option<&'a DeviceInfo>, bool) {
        match &self.cfg.selected {
            Some(saved) => match match_saved(saved, devices) {
                SelectionMatch::ByKey(d) => (Some(d), false),
                SelectionMatch::ByName(d) => (Some(d), true),
                SelectionMatch::NotFound { .. } => (None, false),
            },
            None => (devices.iter().find(|d| d.is_default), false),
        }
    }

    pub(super) fn open(&mut self, info: &DeviceInfo) -> Result<Active, OpenError> {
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
    pub(super) fn activate(&mut self, active: Active) -> Result<(), OpenError> {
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

    pub(super) fn try_open(&mut self, info: &DeviceInfo) -> Result<(), OpenError> {
        let active = self.open(info)?;
        self.activate(active)
    }

    /// STT-02/04: open the selected device, retrying for `open_retry`, then fall back.
    pub(super) fn open_initial(&mut self) -> Result<DeviceInfo, CaptureError> {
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

    pub(super) fn run(&mut self) {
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
                Ok(Msg::Stream(StreamMsg::Glitch { generation, detail })) => {
                    if let Some(a) = self.active.as_ref().filter(|a| a.generation == generation) {
                        self.glitches.note(Instant::now(), a.info.name(), &detail);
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

    pub(super) fn data(&mut self, generation: u64, samples: &[f32]) {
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

    pub(super) fn device_name(&self) -> String {
        self.active
            .as_ref()
            .map(|a| a.info.name().to_owned())
            .unwrap_or_default()
    }

    pub(super) fn quiet_change(&self, change: QuietChange) {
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
    pub(super) fn reset_quiet(&mut self) {
        if self.quiet.sending_silence() {
            self.emit(CaptureEvent::NoticeCleared(NoticeKind::SendingSilence));
        }
        if self.quiet.too_quiet() {
            self.emit(CaptureEvent::NoticeCleared(NoticeKind::TooQuiet));
        }
        self.quiet.reset();
    }
}
