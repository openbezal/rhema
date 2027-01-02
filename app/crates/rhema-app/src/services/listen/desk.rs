//! What listening does to the desk. Everything here runs on the UI thread and first checks that the
//! run it speaks for is still the one the operator is listening to.

use rhema_audio::{AudioNotice, NoticeKind};
use rhema_core::{Action, AutoKind, CardIn, Desk, Input, Outcome, Passage, RunId, Score, Seen, Segment, SessionRev, Source, TranslationCode};
use rhema_detect::{DetectionEvent, Emitted, ReadingEvent, Transcript};
use rhema_stt::SttStatus;
use rhema_ui::listening::{Bar, Mic, Note, since};
use rhema_ui::{AppState, Reveal, apply, verse_key};

use super::{detect, wording};

/// The bar, meter and notes are about `run`.
fn shown(s: &AppState, run: RunId) -> bool {
    s.listening.run == Some(run)
}

/// Words are coming through.
fn started(s: &mut AppState, run: RunId) {
    if shown(s, run) && s.core.run != Some(run) {
        apply(s, Input::RunStarted(run));
        s.listening.bar = Bar::Listening { since: s.now };
    }
}

pub fn status(s: &mut AppState, run: RunId, st: SttStatus) {
    if !shown(s, run) {
        return;
    }
    let since = s.listening.bar.since();
    match st {
        SttStatus::Live => started(s, run),
        SttStatus::Reconnecting { .. } | SttStatus::Offline { .. } => {
            if let Some(since) = since {
                s.listening.bar = Bar::Reconnecting { since };
            }
            if let SttStatus::Offline { .. } = st {
                s.listening.notes.insert(Note::Connection, wording::OFFLINE.into());
            }
        }
        SttStatus::Recovered => {
            if let Some(since) = since {
                s.listening.bar = Bar::Listening { since };
            }
            s.listening.notes.remove(&Note::Connection);
        }
        // `Failed` ends the run, and `ended` says why.
        SttStatus::Connecting | SttStatus::ViaProxy | SttStatus::Failed(_) => {}
    }
}

/// A partial or final: shown at once, then handed to the detector with what the operator had chosen
/// at this moment.
pub fn heard(s: &mut AppState, run: RunId, session: SessionRev, segment: Segment, is_final: bool, detector: &flume::Sender<detect::Work>) {
    // The first words can arrive just before the provider says it is live.
    started(s, run);
    let input = Input::Transcript { segment: segment.clone(), is_final, session, run };
    if apply(s, input) != Outcome::Applied {
        return;
    }
    let slide = |s: &AppState| s.core.song().map(|l| l.rev);
    let before = slide(s);
    rhema_ui::songs::heard(s, &segment, is_final);
    if slide(s) != before {
        let slide = s.core.live_song().map_or(0, |c| c.number);
        tracing::info!(target: "listen", "the singing brought slide {slide} at {:.1} s", segment.end_ms as f64 / 1000.0);
    }
    // Lyrics are full of scripture, and none of it is a verse to show.
    if s.core.desk == Desk::Songs && s.core.live_song().is_some() {
        return;
    }
    let stamp = Stamp { run, seen: s.core.seen(), primary: s.core.primary.clone(), replayed: segment.replayed };
    detect::send(
        detector,
        detect::Work::Heard {
            transcript: Transcript {
                session,
                run,
                utterance: segment.utterance,
                seq: 0,
                text: segment.text.to_string(),
                is_final,
            },
            threshold: s.core.detect_threshold,
            stamp,
        },
    );
}

/// The run is over: `why` when the operator did not ask for it.
pub fn ended(s: &mut AppState, run: RunId, why: Option<String>) {
    let ours = shown(s, run);
    if s.core.run == Some(run) {
        apply(s, Input::RunEnded(run));
    } else if ours {
        apply(s, Input::StartFailed);
    }
    if ours {
        let bar = match (why, s.listening.bar.since()) {
            (Some(why), _) => Bar::Error(why),
            (None, Some(at)) => Bar::Stopped { ms: since(s.now, at) },
            (None, None) => Bar::Idle,
        };
        s.listening.end(bar);
    }
    if s.core.reading && s.core.run.is_none() {
        apply(s, Input::ReadingActive(false));
    }
}

pub fn notice(s: &mut AppState, run: RunId, n: &AudioNotice) {
    if !shown(s, run) {
        return;
    }
    let text = wording::notice(n);
    let l = &mut s.listening;
    match n {
        AudioNotice::SendingSilence { .. } => {
            l.mic = Mic::Silent;
            l.notes.insert(Note::Mic, text);
        }
        AudioNotice::TooQuiet { .. } => {
            l.mic = Mic::Quiet;
            l.notes.insert(Note::Mic, text);
        }
        // Sound that piled up for want of a connection says nothing about the computer.
        AudioNotice::FallingBehind { .. } if l.bar == Bar::Connecting => {}
        AudioNotice::FallingBehind { .. } => {
            l.notes.insert(Note::Behind, text);
        }
        AudioNotice::Switched { .. } => {
            l.notes.insert(Note::Switched, text);
        }
        AudioNotice::Returned { .. } => {
            l.notes.remove(&Note::Switched);
            s.toast(text);
        }
        AudioNotice::NameMatched { .. } => s.toast(text),
    }
}

pub fn notice_cleared(s: &mut AppState, run: RunId, kind: NoticeKind) {
    if !shown(s, run) {
        return;
    }
    let l = &mut s.listening;
    match kind {
        NoticeKind::SendingSilence | NoticeKind::TooQuiet => {
            // Silence and "very quiet" can overlap; only clear the one that is showing.
            let showing = if kind == NoticeKind::TooQuiet { Mic::Quiet } else { Mic::Silent };
            if l.mic == showing {
                l.mic = Mic::Good;
                l.notes.remove(&Note::Mic);
            }
        }
        NoticeKind::FallingBehind => {
            l.notes.remove(&Note::Behind);
        }
        NoticeKind::Switched => {
            l.notes.remove(&Note::Switched);
        }
    }
}

/// The mic stopped (`Some`), or one is working again (`None`).
pub fn mic_lost(s: &mut AppState, run: RunId, device: Option<&str>) {
    if !shown(s, run) {
        return;
    }
    let l = &mut s.listening;
    match device {
        Some(device) => {
            l.mic = Mic::Lost;
            l.notes.insert(Note::Mic, wording::mic_lost(device));
        }
        None if l.mic == Mic::Lost => {
            l.mic = Mic::Good;
            l.notes.remove(&Note::Mic);
        }
        None => {}
    }
}

/// What was true when a transcript was handed to the detector; comes back with what it found.
#[derive(Clone, Debug)]
pub struct Stamp {
    pub run: RunId,
    pub seen: Seen,
    pub primary: TranslationCode,
    /// Heard again after a reconnect: it may be listed, but never acts by itself (STT-29).
    pub replayed: bool,
}

pub fn found(s: &mut AppState, stamp: &Stamp, events: Vec<Emitted>) {
    if s.core.run != Some(stamp.run) {
        return;
    }
    // After Stop, the last words may still be listed but no longer act.
    let may_act = !stamp.replayed && shown(s, stamp.run);
    for e in events {
        let session = e.session;
        let act = e.core_input(stamp.seen).filter(|_| may_act);
        match e.event {
            DetectionEvent::Direct(c) => {
                let card = CardIn {
                    passage: c.passage,
                    score: Score::Confidence(thousandths(c.confidence)),
                    heard: None,
                    reason: None,
                };
                apply(s, Input::DirectCard { card, session });
            }
            DetectionEvent::Withdrawn { passage } => {
                apply(s, Input::DirectWithdrawn { passage, session });
            }
            // Asked for a translation by voice; the operator choosing one meanwhile wins.
            DetectionEvent::TranslationSwitch { code } if may_act && s.core.primary == stamp.primary => {
                if session == s.core.session {
                    apply(s, Input::Action { action: Action::TranslationSet(code), source: Source::Automatic(AutoKind::Voice) });
                }
            }
            DetectionEvent::TranslationUnavailable { name } if may_act => s.toast(wording::not_installed(&name)),
            DetectionEvent::Reading(ReadingEvent::Advance { .. } | ReadingEvent::Staged { .. })
            | DetectionEvent::TranslationSwitch { .. }
            | DetectionEvent::TranslationUnavailable { .. }
            | DetectionEvent::Paraphrase(_) => {}
        }
        if let Some(Input::Detected { passage, .. }) = &act {
            let passage = *passage;
            let before = s.core.preview_rev;
            if let Some(input) = act {
                apply(s, input);
            }
            follow(s, passage, before);
        }
    }
}

/// With Follow on the Bible list goes where Preview was just taken.
fn follow(s: &mut AppState, p: Passage, before: u64) {
    if s.core.follow && s.core.preview == Some(p) && s.core.preview_rev == before {
        s.ui.browse = None;
        s.ui.reveal = Some(Reveal::if_hidden(verse_key(p.first())));
    }
}

pub fn reading(s: &mut AppState, run: RunId, active: bool) {
    if s.core.run == Some(run) && s.core.reading != active {
        apply(s, Input::ReadingActive(active));
    }
}

pub fn paraphrases(s: &mut AppState, run: RunId, session: SessionRev, batch: Vec<CardIn>) {
    if s.core.run == Some(run) {
        apply(s, Input::Paraphrases { batch, session });
    }
}

/// A 0–1 score as the thousandths `Core` keeps.
pub fn thousandths(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 1000.0).round() as u16
}
