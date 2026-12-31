//! Stalls, rebuilds, fallback to another device and switching back (STT-05).

use super::actor::*;
use super::*;

impl<B: Backend> Actor<B> {
    /// STT-05/07: the active stream errored or went quiet. Drop it and schedule a rebuild.
    pub(super) fn stall(&mut self, detail: String) {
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

    pub(super) fn housekeeping(&mut self, now: Instant) {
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
    pub(super) fn recover(&mut self, now: Instant) {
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
    pub(super) fn fall_back(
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
    pub(super) fn probe_selected(&mut self) {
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
    pub(super) fn check_behind(&mut self) {
        let stats = self.frames.stats();
        let raw = self.raw_dropped.load(Ordering::Relaxed);
        let dropped = stats.dropped() + raw;
        // A frame dropped from the queue was counted when it was put there.
        let all = stats.sent() + raw;
        let (a0, d0) = self.behind_base;
        self.behind_base = (all, dropped);
        let dd = dropped.saturating_sub(d0);
        let total = all.saturating_sub(a0);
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

pub(super) fn reason_of(e: &OpenError, otherwise: SwitchReason) -> SwitchReason {
    match e {
        OpenError::Busy => SwitchReason::Busy,
        OpenError::Missing => SwitchReason::Missing,
        _ => otherwise,
    }
}
