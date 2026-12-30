//! `FakeProvider`: replays a timed transcript script (STT-49). For tests and debug builds.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::BoxFuture;
use crate::event::{SttEvent, SttFailure, SttStatus};
use crate::key::ApiKey;
use crate::provider::{
    AudioRx, Emitter, RunHandle, RunToken, SttProvider, SttRunConfig, SttStartError, SttTx,
};

/// One scripted event, emitted `after` the previous one.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptStep {
    pub after: Duration,
    pub event: SttEvent,
}

/// Emits Connecting → Live, then the script, while consuming audio like a real provider.
#[derive(Debug, Clone, Default)]
pub struct FakeProvider {
    script: Vec<ScriptStep>,
    fail_start: Option<SttFailure>,
    frames: Arc<AtomicU64>,
}

impl FakeProvider {
    pub fn new(script: Vec<ScriptStep>) -> Self {
        Self {
            script,
            ..Self::default()
        }
    }

    /// Every start fails with `f`.
    pub fn failing(f: SttFailure) -> Self {
        Self {
            fail_start: Some(f),
            ..Self::default()
        }
    }

    /// Audio frames consumed so far, across runs.
    pub fn frames_consumed(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
}

impl SttProvider for FakeProvider {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn check_key(&self, _: ApiKey) -> BoxFuture<'_, Result<(), SttFailure>> {
        Box::pin(async { self.fail_start.clone().map_or(Ok(()), Err) })
    }

    fn start(
        &self,
        cfg: SttRunConfig,
        audio: AudioRx,
        events: SttTx,
        token: RunToken,
    ) -> BoxFuture<'_, Result<RunHandle, SttStartError>> {
        Box::pin(async move {
            let emitter = Emitter::new(events, cfg.session_rev, token.run);
            emitter.emit(SttEvent::Status(SttStatus::Connecting)).await;
            if token.is_cancelled() {
                return Err(SttStartError::Cancelled);
            }
            if let Some(f) = &self.fail_start {
                emitter
                    .emit(SttEvent::Status(SttStatus::Failed(f.clone())))
                    .await;
                return Err(f.clone().into());
            }
            emitter.emit(SttEvent::Status(SttStatus::Live)).await;
            let script = self.script.clone();
            let frames = self.frames.clone();
            let task_token = token.clone();
            let join = tokio::spawn(async move {
                let mut steps = script.into_iter();
                let mut next = steps.next();
                let mut due =
                    tokio::time::Instant::now() + next.as_ref().map_or(Duration::ZERO, |s| s.after);
                let mut audio_open = true;
                loop {
                    tokio::select! {
                        biased;
                        _ = task_token.cancelled() => break,
                        _ = tokio::time::sleep_until(due), if next.is_some() => {
                            if let Some(step) = next.take() {
                                emitter.emit(step.event).await;
                            }
                            next = steps.next();
                            if let Some(s) = &next {
                                due += s.after;
                            }
                        }
                        f = audio.recv_async(), if audio_open => match f {
                            Ok(_) => { frames.fetch_add(1, Ordering::Relaxed); }
                            Err(_) => audio_open = false,
                        },
                    }
                }
            });
            Ok(RunHandle::new(token, join, Duration::from_secs(3), "fake"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::RunId;
    use rhema_audio::Frame;
    use rhema_core::SessionRev;

    fn partial(text: &str) -> SttEvent {
        SttEvent::Partial {
            text: text.into(),
            words: vec![],
            audio_start_ms: 0,
            audio_end_ms: 0,
            replayed: false,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn replays_script_tagged_and_stops() {
        let script = vec![
            ScriptStep {
                after: Duration::from_millis(100),
                event: partial("turn to"),
            },
            ScriptStep {
                after: Duration::from_millis(400),
                event: partial("turn to john"),
            },
        ];
        let p = FakeProvider::new(script);
        let (atx, arx) = flume::bounded(16);
        let (etx, erx) = flume::bounded(16);
        let token = RunToken::new(RunId(7));
        let h = p
            .start(SttRunConfig::new(SessionRev(3), None), arx, etx, token)
            .await
            .unwrap();
        atx.send(Frame::silent(0)).unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let got: Vec<_> = erx.try_iter().collect();
        assert!(
            got.iter()
                .all(|e| e.run == RunId(7) && e.session_rev == SessionRev(3))
        );
        let kinds: Vec<_> = got.into_iter().map(|e| e.event).collect();
        assert_eq!(
            kinds,
            vec![
                SttEvent::Status(SttStatus::Connecting),
                SttEvent::Status(SttStatus::Live),
                partial("turn to"),
                partial("turn to john")
            ]
        );
        assert_eq!(p.frames_consumed(), 1);
        assert_eq!(h.stop().await, crate::StopOutcome::Joined);
    }

    #[tokio::test(start_paused = true)]
    async fn failing_start_leaves_nothing() {
        let p = FakeProvider::failing(SttFailure::KeyRejected);
        let (_atx, arx) = flume::bounded(1);
        let (etx, erx) = flume::bounded(16);
        let r = p
            .start(
                SttRunConfig::new(SessionRev(0), None),
                arx,
                etx,
                RunToken::new(RunId(1)),
            )
            .await;
        assert_eq!(
            r.err(),
            Some(SttStartError::Failed(SttFailure::KeyRejected))
        );
        assert!(
            erx.try_iter()
                .any(|e| e.event == SttEvent::Status(SttStatus::Failed(SttFailure::KeyRejected)))
        );
    }
}
