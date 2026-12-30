//! The detection thread. One worker takes everything in order, so nothing heard after a new session
//! can be read in the light of what came before it (ARCH-09, ARCH-30).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use rhema_core::{Passage, SessionRev, TranslationCode};
use rhema_detect::{Detector, Input, MonotonicClock, Output, ParaphraseJob, RunId, Settings, Transcript};

use super::desk::{self, Stamp};
use super::{Bible, Desk};

pub enum Work {
    /// `threshold` is the one set when this was heard, in thousandths.
    Heard { transcript: Transcript, threshold: u16, stamp: Stamp },
    OperatorPresent(Passage),
    StopReading,
    Reset(SessionRev),
}

/// Hand over work without ever waiting.
pub fn send(tx: &flume::Sender<Work>, w: Work) {
    if let Err(flume::TrySendError::Full(_)) = tx.try_send(w) {
        tracing::error!(target: "detect", "the detector is stuck; speech was not checked for references");
    }
}

pub fn spawn(work: flume::Receiver<Work>, bible: Bible, jobs: Option<flume::Sender<ParaphraseJob>>, desk: Desk) {
    let worker = Worker { detector: None, bible, jobs, desk, reading: false };
    let spawned = std::thread::Builder::new().name("rhema-detect".into()).spawn(move || worker.run(&work));
    if let Err(e) = spawned {
        tracing::error!(target: "detect", "could not start: {e}");
    }
}

struct Worker {
    /// Made on first use, when the primary translation is known.
    detector: Option<Detector>,
    bible: Bible,
    jobs: Option<flume::Sender<ParaphraseJob>>,
    desk: Desk,
    /// Whether the desk was last told a reading is being followed.
    reading: bool,
}

impl Worker {
    fn run(mut self, work: &flume::Receiver<Work>) {
        let mut waiting: VecDeque<Work> = VecDeque::new();
        loop {
            if waiting.is_empty() {
                match work.recv() {
                    Ok(w) => waiting.push_back(w),
                    Err(_) => return,
                }
            }
            waiting.extend(work.try_iter());
            let Some(next) = waiting.pop_front() else { continue };
            // A newer version of the same sentence is already here.
            if let Work::Heard { transcript: t, .. } = &next
                && !t.is_final
                && waiting.iter().any(|w| matches!(w, Work::Heard { transcript: n, .. } if n.utterance == t.utterance))
            {
                continue;
            }
            if catch_unwind(AssertUnwindSafe(|| self.handle(next))).is_err() {
                tracing::error!(target: "detect", "the detector failed on one sentence and was restarted");
                self.detector = None;
            }
        }
    }

    fn handle(&mut self, w: Work) {
        match w {
            Work::Heard { transcript, threshold, stamp } => self.heard(transcript, threshold, stamp),
            Work::OperatorPresent(passage) => {
                if let Some(d) = &mut self.detector {
                    let session = d.session();
                    d.handle(Input::OperatorPresent { session, passage });
                }
            }
            Work::StopReading => self.tell(Input::StopReading),
            Work::Reset(session) => self.tell(Input::Reset { session }),
        }
    }

    fn tell(&mut self, i: Input) {
        if let Some(d) = &mut self.detector {
            d.handle(i);
        }
    }

    fn detector(&mut self, primary: &TranslationCode) -> &mut Detector {
        self.detector.get_or_insert_with(|| {
            // Asking for a translation by voice is on (open question B7).
            let settings = Settings { voice_translation: true, ..Settings::new(primary.clone()) };
            Detector::new(self.bible.clone(), Arc::new(MonotonicClock::new()), settings)
        })
    }

    fn heard(&mut self, t: Transcript, threshold: u16, stamp: Stamp) {
        let run: RunId = t.run;
        let d = self.detector(&stamp.primary);
        let auto_threshold = f32::from(threshold) / 1000.0;
        if d.settings().primary != stamp.primary || d.settings().auto_threshold != auto_threshold {
            let settings = Settings { primary: stamp.primary.clone(), auto_threshold, ..d.settings().clone() };
            d.handle(Input::SetSettings(settings));
        }
        let Output { events, paraphrase } = d.handle(Input::Transcript(t));
        let reading = d.reading_position().is_some() && !d.reading_paused();
        if !events.is_empty() {
            self.desk.update(move |s, _| desk::found(s, &stamp, events));
        }
        if reading != self.reading {
            self.reading = reading;
            self.desk.update(move |s, _| desk::reading(s, run, reading));
        }
        if let (Some(job), Some(jobs)) = (paraphrase, &self.jobs)
            && jobs.try_send(job).is_err()
        {
            tracing::warn!(target: "detect", "paraphrase search is behind; one sentence was skipped");
        }
    }
}
