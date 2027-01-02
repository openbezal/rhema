//! Listening end to end: scripted microphone → scripted transcription → `Core` → the real detector
//! → cards on the desk. No microphone is opened and nothing is sent anywhere.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rhema_audio::CaptureConfig;
use rhema_audio::testing::{Behaviour, ScriptedBackend, fast_timings};
use rhema_core::{Action, OperatorVia, TranslationCode, VerseLookup};
use rhema_stt::{
    ApiKey, AudioRx, BoxFuture, FakeProvider, RunHandle, RunToken, ScriptStep, SttEvent, SttFailure, SttProvider, SttRunConfig,
    SttStartError, SttStatus, SttTx,
};
use rhema_ui::dispatch;
use rhema_ui::listening::{Bar, Mic, Note};
use rhema_ui::settings::{self, KeyCheck, MicTest};

use super::*;
use crate::services::listen::{Deps, Listen};

const JOHN_3_16: &str = "turn with me to john chapter three verse sixteen";
const ROMANS_8_28: &str = "and now romans chapter eight verse twenty eight";

/// A desk with the listening service on scripted devices.
struct Rig {
    rt: Runtime<AppState>,
    mic: ScriptedBackend,
    /// Stops the scripted sound.
    silence: Arc<AtomicBool>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.silence.store(true, Ordering::Relaxed);
    }
}

fn rig_with(
    provider: Arc<dyn SttProvider>,
    mic: ScriptedBackend,
    key: Option<&'static str>,
    prepare: impl FnOnce(&Listen),
) -> Rig {
    let silence = Arc::new(AtomicBool::new(false));
    mic.spawn_feeder(silence.clone());
    let deps = Deps {
        backend: mic.clone(),
        capture: CaptureConfig { timings: fast_timings(), ..CaptureConfig::default() },
        provider,
        key: Arc::new(move || key.and_then(ApiKey::new)),
    };
    let app = crate::app(crate::Setup::default(), |desk| {
        let listen = Listen::new(desk, deps);
        prepare(&listen);
        Some(listen)
    });
    let rt = app.headless_runtime_with_on_ready((1512.0, 945.0), Env::new(true, 1.0));
    let mut rig = Rig { rt, mic, silence };
    settle(&mut rig.rt);
    rig
}

fn good_mic() -> ScriptedBackend {
    ScriptedBackend::with(&[("a", "Pulpit mic", true, Behaviour::Deliver)])
}

fn rig(provider: impl SttProvider + 'static) -> Rig {
    rig_with(Arc::new(provider), good_mic(), Some("test"), |_| {})
}

impl Rig {
    /// Draw frames until `done`, in real time, for at most thirty seconds.
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&AppState) -> bool) {
        let limit = Instant::now() + Duration::from_secs(30);
        while !done(&self.rt.state) {
            assert!(Instant::now() < limit, "never happened: {what} (bar: {:?})", self.rt.state.listening.bar);
            self.rt.frame(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(3));
        }
        settle(&mut self.rt);
    }

    /// Give anything that should not happen a fair chance to.
    fn quiet_moment(&mut self) {
        for _ in 0..40 {
            self.rt.frame(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn until_mic_closed(&mut self) {
        let limit = Instant::now() + Duration::from_secs(5);
        while self.mic.open_streams() > 0 {
            assert!(Instant::now() < limit, "the microphone stayed open");
            self.quiet_moment();
        }
    }

    fn toggle(&mut self) {
        click(&mut self.rt, "listen-toggle");
    }

    fn act(&mut self, a: Action) {
        self.rt.update(|s, _| {
            dispatch(s, a, OperatorVia::Ui);
        });
        settle(&mut self.rt);
    }
}

fn direct(s: &AppState) -> Vec<Passage> {
    s.core.feeds.direct.iter().map(|c| c.passage).collect()
}

fn finals(s: &AppState) -> usize {
    s.core.feeds.transcript.finals.len()
}

fn partial(text: &str) -> SttEvent {
    SttEvent::Partial { text: text.into(), words: vec![], audio_start_ms: 0, audio_end_ms: 0, replayed: false }
}

fn heard(text: &str, replayed: bool) -> SttEvent {
    SttEvent::Final {
        text: text.into(),
        words: vec![],
        confidence: 0.98,
        speech_final: true,
        audio_start_ms: 0,
        audio_end_ms: 900,
        replayed,
    }
}

fn say(events: impl IntoIterator<Item = SttEvent>) -> FakeProvider {
    let after = Duration::from_millis(60);
    FakeProvider::new(events.into_iter().map(|event| ScriptStep { after, event }).collect())
}

/// A provider that is told what to say while it runs, and can be left connecting for ever.
#[derive(Clone, Default)]
struct Puppet(Arc<PuppetState>);

#[derive(Default)]
struct PuppetState {
    stuck: bool,
    say: Mutex<Option<flume::Sender<SttEvent>>>,
    /// Connections open right now.
    open: AtomicUsize,
    keyterms: AtomicUsize,
    language: Mutex<String>,
}

struct Connection(Arc<PuppetState>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Puppet {
    fn stuck() -> Self {
        Self(Arc::new(PuppetState { stuck: true, ..PuppetState::default() }))
    }

    fn say(&self, e: SttEvent) {
        self.0.say.lock().unwrap().as_ref().expect("running").send(e).unwrap();
    }

    fn open(&self) -> usize {
        self.0.open.load(Ordering::SeqCst)
    }
}

impl SttProvider for Puppet {
    fn id(&self) -> &'static str {
        "puppet"
    }

    fn start(&self, cfg: SttRunConfig, audio: AudioRx, tx: SttTx, token: RunToken) -> BoxFuture<'_, Result<RunHandle, SttStartError>> {
        Box::pin(async move {
            self.0.open.fetch_add(1, Ordering::SeqCst);
            self.0.keyterms.store(cfg.keyterms.len(), Ordering::SeqCst);
            self.0.language.lock().unwrap().clone_from(&cfg.language);
            let connection = Connection(self.0.clone());
            if self.0.stuck {
                token.cancelled().await;
                return Err(SttStartError::Cancelled);
            }
            let (say, said) = flume::unbounded();
            *self.0.say.lock().unwrap() = Some(say);
            let (session_rev, run) = (cfg.session_rev, token.run);
            let tag = move |event| rhema_stt::Tagged { session_rev, run, at_ms: 0, event };
            tx.send_async(tag(SttEvent::Status(SttStatus::Live))).await.ok();
            let stop = token.clone();
            let join = tokio::spawn(async move {
                let _connection = connection;
                loop {
                    tokio::select! {
                        () = stop.cancelled() => return,
                        Ok(e) = said.recv_async() => { tx.send_async(tag(e)).await.ok(); }
                        Ok(_) = audio.recv_async() => {}
                    }
                }
            });
            Ok(RunHandle::new(token.clone(), join, Duration::from_secs(1), "puppet"))
        })
    }
}

/// A Bible that can be made to answer slowly, to hold the detector up.
struct SlowBible {
    inner: crate::demo::DemoBible,
    gate: Arc<Gate>,
}

#[derive(Default)]
struct Gate {
    shut: Mutex<bool>,
    changed: Condvar,
    waiting: AtomicUsize,
}

impl Gate {
    fn shut(&self, on: bool) {
        *self.shut.lock().unwrap() = on;
        self.changed.notify_all();
    }

    fn pass(&self) {
        let shut = self.shut.lock().unwrap();
        if *shut {
            self.waiting.fetch_add(1, Ordering::SeqCst);
            drop(self.changed.wait_while(shut, |s| *s).unwrap());
        }
    }
}

impl VerseLookup for SlowBible {
    fn text(&self, code: &TranslationCode, r: PassageRef) -> Option<Arc<str>> {
        self.gate.pass();
        self.inner.text(code, r)
    }
    fn max_verse(&self, book: u8, chapter: u16) -> Option<u16> {
        self.gate.pass();
        self.inner.max_verse(book, chapter)
    }
    fn has_translation(&self, code: &TranslationCode) -> bool {
        self.inner.has_translation(code)
    }
}

#[test]
fn a_spoken_reference_becomes_a_card() {
    let provider = say([partial("turn with me to john chapter"), heard(JOHN_3_16, false)]);
    let mut r = rig(provider.clone());
    r.toggle();
    r.until("a card", |s| !s.core.feeds.direct.is_empty());
    let s = &r.rt.state;
    assert_eq!(direct(s), [v(43, 3, 16)]);
    assert_eq!(&*s.core.feeds.transcript.finals[0].text, JOHN_3_16);
    assert!(matches!(s.listening.bar, Bar::Listening { .. }));
    assert_eq!(s.core.live_passage(), None, "Auto is off: nothing presents itself");
    assert!(r.rt.find(&format!("direct-{}", s.core.feeds.direct[0].id)).is_some(), "drawn on the desk");
    r.until("sound on the meter", |s| s.listening.meter.bars()[0] > 0.0);
    r.toggle();
    assert!(matches!(r.rt.state.listening.bar, Bar::Stopped { .. }), "Stop shows at once");
    r.until("the run to end", |s| s.core.run.is_none());
    r.until_mic_closed();
    let frames = provider.frames_consumed();
    assert!(frames > 0, "the microphone's sound reached the provider");
    r.quiet_moment();
    assert_eq!(provider.frames_consumed(), frames, "nothing is listening any more");
}

#[test]
fn auto_presents_a_spoken_reference_and_follow_moves_the_list() {
    let mut r = rig(say([heard(JOHN_3_16, false)]));
    r.act(Action::AutoSet(true));
    r.act(Action::FollowSet(true));
    r.toggle();
    r.until("John 3:16 on screen", |s| s.core.live_passage() == Some(v(43, 3, 16)));
    assert_eq!(r.rt.state.core.preview, Some(v(43, 3, 16)));
    assert!(r.rt.find("verse-43-3-16").is_some(), "the Bible list went there");
}

#[test]
fn a_later_operator_action_beats_a_slow_detection() {
    let gate = Arc::new(Gate::default());
    let puppet = Puppet::default();
    let slow = Arc::new(SlowBible { inner: crate::demo::DemoBible::kjv(), gate: gate.clone() });
    let mut r = rig_with(Arc::new(puppet.clone()), good_mic(), Some("test"), |l| l.open(slow, None));
    r.act(Action::AutoSet(true));
    r.toggle();
    r.until("listening", |s| s.core.run.is_some());
    gate.shut(true);
    puppet.say(heard(JOHN_3_16, false));
    r.until("the words", |s| finals(s) == 1);
    let limit = Instant::now() + Duration::from_secs(5);
    while gate.waiting.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < limit, "the detector never looked anything up");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The detector is still thinking when the operator presents something else.
    r.act(Action::PresentPassage(v(1, 1, 5)));
    assert_eq!(r.rt.state.core.live_passage(), Some(v(1, 1, 5)));
    gate.shut(false);
    r.until("the card", |s| direct(s) == [v(43, 3, 16)]);
    r.quiet_moment();
    assert_eq!(r.rt.state.core.live_passage(), Some(v(1, 1, 5)), "the operator's verse stays");
    // The next reference is newer than the operator's choice, so Auto works again.
    puppet.say(heard(ROMANS_8_28, false));
    r.until("Romans 8:28 on screen", |s| s.core.live_passage() == Some(v(45, 8, 28)));
}

#[test]
fn stopping_while_connecting_leaves_nothing_running() {
    let puppet = Puppet::stuck();
    let mut r = rig(puppet.clone());
    r.toggle();
    assert_eq!(r.rt.state.listening.bar, Bar::Connecting);
    let p = puppet.clone();
    r.until("connecting", move |_| p.open() == 1);
    assert_eq!(r.mic.open_streams(), 1);
    assert!(puppet.0.keyterms.load(Ordering::SeqCst) > 50, "Bible names are sent as hints");
    r.toggle();
    assert_eq!(r.rt.state.listening.bar, Bar::Idle);
    r.until_mic_closed();
    let p = puppet.clone();
    r.until("the connection to close", move |_| p.open() == 0);
    r.quiet_moment();
    let s = &r.rt.state;
    assert!(!s.core.listening && s.core.run.is_none() && s.listening.run.is_none());
    assert_eq!(s.listening.bar, Bar::Idle, "a cancelled start is not an error");
}

#[test]
fn a_new_session_right_after_stop_hears_nothing_from_the_old_one() {
    let puppet = Puppet::stuck();
    let mut r = rig(puppet.clone());
    r.toggle();
    let p = puppet.clone();
    r.until("connecting", move |_| p.open() == 1);
    let before = r.rt.state.core.session;
    r.act(Action::SessionNew);
    assert_eq!(r.rt.state.core.session, before, "refused while listening");
    r.toggle();
    r.act(Action::SessionNew);
    assert_ne!(r.rt.state.core.session, before);
    r.until_mic_closed();
    let p = puppet.clone();
    r.until("the connection to close", move |_| p.open() == 0);
    let s = &r.rt.state;
    assert!(!s.core.listening && s.core.run.is_none());
    assert_eq!(s.listening.bar, Bar::Idle);
}

#[test]
fn the_chosen_language_is_listened_for_from_the_next_start() {
    let puppet = Puppet::default();
    let mut r = rig(puppet.clone());
    r.rt.update(|s, _| settings::set_mic(s, |m| m.language = "yo"));
    r.toggle();
    let p = puppet.clone();
    r.until("connecting", move |_| p.open() == 1);
    assert_eq!(*puppet.0.language.lock().unwrap(), "yo");
    assert_eq!(puppet.0.keyterms.load(Ordering::SeqCst), 0, "no English hints");
}

#[test]
fn stop_then_start_at_once_gets_a_second_run() {
    let puppet = Puppet::default();
    let mut r = rig(puppet.clone());
    r.toggle();
    r.until("listening", |s| s.core.run.is_some());
    let first = r.rt.state.core.run;
    puppet.say(heard("good morning", false));
    r.until("the words", |s| finals(s) == 1);
    r.toggle();
    r.toggle();
    r.until("the second run", |s| s.core.run.is_some() && s.core.run != first);
    puppet.say(heard("welcome back", false));
    r.until("the words", |s| finals(s) == 2);
    let ids: Vec<u64> = r.rt.state.core.feeds.transcript.finals.iter().map(|f| f.utterance).collect();
    assert!(ids[0] < ids[1], "sentence numbers carry on across runs: {ids:?}");
    assert_eq!(puppet.open(), 1);
}

#[test]
fn a_card_from_a_partial_goes_when_its_final_disagrees() {
    let puppet = Puppet::default();
    let mut r = rig(puppet.clone());
    r.toggle();
    r.until("listening", |s| s.core.run.is_some());
    puppet.say(partial("john chapter three verse six"));
    r.until("the first guess", |s| direct(s) == [v(43, 3, 6)]);
    puppet.say(heard("john chapter three verse sixteen", false));
    r.until("the correction", |s| direct(s) == [v(43, 3, 16)]);
}

#[test]
fn replayed_text_is_listed_but_never_presents() {
    let puppet = Puppet::default();
    let mut r = rig(puppet.clone());
    r.act(Action::AutoSet(true));
    r.toggle();
    r.until("listening", |s| s.core.run.is_some());
    puppet.say(SttEvent::Status(SttStatus::Reconnecting { attempt: 1, next_in_ms: 500 }));
    r.until("reconnecting", |s| matches!(s.listening.bar, Bar::Reconnecting { .. }));
    puppet.say(SttEvent::Status(SttStatus::Offline { retry_every_ms: 10_000 }));
    r.until("the offline note", |s| s.listening.notes.contains_key(&Note::Connection));
    puppet.say(SttEvent::Status(SttStatus::Recovered));
    puppet.say(heard(JOHN_3_16, true));
    r.until("the card", |s| direct(s) == [v(43, 3, 16)]);
    r.quiet_moment();
    let s = &r.rt.state;
    assert!(matches!(s.listening.bar, Bar::Listening { .. }) && s.listening.notes.is_empty());
    assert_eq!(s.core.live_passage(), None);
    assert_eq!(s.core.preview, None);
    puppet.say(heard(ROMANS_8_28, false));
    r.until("the live one presents", |s| s.core.live_passage() == Some(v(45, 8, 28)));
}

#[test]
fn a_quotation_finds_its_verse_in_the_real_bible() {
    if crate::bible::locate(None, None).is_none() {
        eprintln!("skipped: data/bible.sqlite3 not found");
        return;
    }
    let mut r = rig(say([heard("all things work together for good to them that love god", false)]));
    r.toggle();
    r.until("a paraphrase", |s| !s.core.feeds.paraphrases.is_empty());
    let s = &r.rt.state;
    let top = &s.core.feeds.paraphrases[0];
    assert_eq!(top.passage, v(45, 8, 28));
    assert_eq!(top.score, Score::Keyword, "no percentage is made up");
    assert!(top.reason.is_some());
    assert!(direct(s).is_empty());
}

#[test]
fn without_a_key_or_a_microphone_the_desk_says_so() {
    let mut r = rig_with(Arc::new(say([])), good_mic(), None, |_| {});
    r.until("the reason", |s| s.core.listen_blocked.is_some());
    assert_eq!(r.rt.state.core.listen_blocked.as_deref(), Some("Add a Deepgram key to start listening."));
    text_key(&mut r.rt, "s");
    r.quiet_moment();
    assert!(!r.rt.state.core.listening);
    assert_eq!(r.mic.open_count("a"), 0, "the microphone was never opened");

    let mut r = rig_with(Arc::new(say([])), ScriptedBackend::default(), Some("test"), |_| {});
    r.until("the reason", |s| s.core.listen_blocked.is_some());
    assert!(r.rt.state.core.listen_blocked.as_deref().unwrap().starts_with("No microphone found"));
    r.mic.add("b", "USB mic", true, Behaviour::Deliver);
    r.until("a microphone plugged in later", |s| s.core.listen_blocked.is_none());
}

#[test]
fn a_refused_key_stops_with_a_plain_reason_and_retry() {
    let mut r = rig(FakeProvider::failing(SttFailure::KeyRejected));
    r.toggle();
    r.until("the reason", |s| matches!(s.listening.bar, Bar::Error(_)));
    let s = &r.rt.state;
    assert_eq!(s.listening.bar, Bar::Error("Deepgram did not accept the key. Check it and try again.".into()));
    assert!(!s.core.listening);
    r.until_mic_closed();
    r.toggle();
    assert!(r.rt.state.core.listening || matches!(r.rt.state.listening.bar, Bar::Error(_)), "Retry tries again");
    r.until("the second attempt", |s| matches!(s.listening.bar, Bar::Error(_)));
    assert_eq!(r.mic.open_count("a"), 2);
}

#[test]
fn a_silent_microphone_is_called_out() {
    let mic = ScriptedBackend::with(&[("a", "Pulpit mic", true, Behaviour::Zeros)]);
    let mut r = rig_with(Arc::new(Puppet::default()), mic, Some("test"), |_| {});
    r.toggle();
    r.until("the warning", |s| s.listening.mic == Mic::Silent);
    assert!(r.rt.state.listening.notes[&Note::Mic].contains("Pulpit mic"));
    assert!(r.rt.find("listen-note-mic").is_some());
    r.toggle();
    assert!(r.rt.state.listening.notes.is_empty(), "gone once stopped");
}

#[test]
fn unplugging_the_microphone_moves_to_another_and_says_so() {
    let mic = ScriptedBackend::with(&[
        ("a", "Pulpit mic", true, Behaviour::Deliver),
        ("b", "Laptop mic", false, Behaviour::Deliver),
    ]);
    let mut r = rig_with(Arc::new(Puppet::default()), mic, Some("test"), |_| {});
    r.toggle();
    r.until("listening", |s| s.core.run.is_some());
    r.mic.unplug("a");
    r.until("the switch", |s| s.listening.notes.contains_key(&Note::Switched));
    r.until("sound again", |s| s.listening.mic == Mic::Good);
    assert!(r.rt.state.listening.notes[&Note::Switched].contains("Laptop mic"));
    assert!(r.rt.state.core.run.is_some(), "transcription carried on");
}

/// Settings' microphone side, on scripted devices.
#[test]
fn the_level_test_opens_the_chosen_microphone_and_gives_way_to_listening() {
    let mic = ScriptedBackend::with(&[
        ("a", "Pulpit mic", true, Behaviour::Deliver),
        ("b", "Mixer", false, Behaviour::Deliver),
        ("c", "Taken", false, Behaviour::Busy),
    ]);
    let mut r = rig_with(Arc::new(say([])), mic, Some("test"), |_| {});
    r.rt.update(|s, _| settings::open(s, settings::Section::Listening));
    r.until("the list", |s| matches!(&s.ui.settings.mics, Some(Ok(l)) if l.len() == 3));
    let list = r.rt.state.ui.settings.mics.clone().unwrap().unwrap();
    assert!(list[0].is_default && list[0].name == "Pulpit mic");

    let pick = |r: &mut Rig, name: &str| {
        let m = list.iter().find(|m| m.name == name).unwrap();
        click(&mut r.rt, &format!("mic-{}", m.id));
    };
    pick(&mut r, "Mixer");
    click(&mut r.rt, "mic-test");
    r.until("the mixer's level", |s| {
        s.ui.settings.test == MicTest::On("Mixer".into()) && s.ui.settings.meter.level() > 0.0
    });
    let before = r.rt.state.ui.settings.meter.level();
    r.rt.update(|s, _| settings::set_number(s, settings::GAIN_ID, -24.0));
    r.until("a lower level at once", |s| s.ui.settings.meter.level() < before);
    assert_eq!((r.mic.open_count("a"), r.mic.open_count("b")), (0, 1), "the volume does not open it again");
    assert!(!r.rt.state.core.listening, "a test never transcribes");

    // Starting to listen takes the microphone over from the test.
    r.act(Action::ListenToggle);
    r.until("listening", |s| matches!(s.listening.bar, Bar::Listening { .. }));
    r.until("the end of the test", |s| s.ui.settings.test == MicTest::Off);
    assert_eq!((r.mic.open_count("b"), r.mic.open_streams()), (2, 1), "the same microphone, once");
    r.act(Action::ListenToggle);
    r.until_mic_closed();

    // One that is in use says so, and closing Settings ends a test.
    r.rt.update(|s, _| settings::set_mic(s, |m| m.auto_switch = false));
    pick(&mut r, "Taken");
    r.rt.update(|s, _| settings::test(s, true));
    r.until("the trouble", |s| matches!(s.ui.settings.test, MicTest::Failed(_)));
    pick(&mut r, "Mixer");
    r.rt.update(|s, _| settings::test(s, true));
    r.until("the test", |s| matches!(s.ui.settings.test, MicTest::On(_)));
    press(&mut r.rt, Key::Escape, false);
    r.until_mic_closed();
}

#[test]
fn checking_the_key_tells_what_deepgram_said() {
    for (provider, want) in [
        (say([]), KeyCheck::Good),
        (FakeProvider::failing(SttFailure::KeyRejected), KeyCheck::Bad("Deepgram does not accept this key.".into())),
    ] {
        let mut r = rig(provider);
        r.rt.update(|s, _| settings::check_key(s));
        r.until("an answer", |s| !matches!(s.ui.settings.key_check, KeyCheck::Asking));
        assert_eq!(r.rt.state.ui.settings.key_check, want);
        assert_eq!(r.mic.open_count("a"), 0);
    }
}

#[test]
fn the_computer_stays_awake_while_rhema_listens_or_an_output_is_on() {
    let mut rt = super::desk(false);
    assert!(!rt.state.ui.awake);
    rt.update(|s, _| s.listening.bar = Bar::Connecting);
    settle(&mut rt);
    assert!(rt.state.ui.awake);
    rt.update(|s, _| s.listening.bar = Bar::Idle);
    settle(&mut rt);
    assert!(!rt.state.ui.awake);
}

/// Counts how often it is told to get ready.
struct Lazy(Arc<AtomicUsize>, rhema_detect::Rarity);

impl rhema_detect::PassageSearch for Lazy {
    fn fts(&self, _: &rhema_detect::FtsQuery, _: usize) -> Vec<rhema_detect::FtsHit> {
        Vec::new()
    }
    fn nearest(&self, _: &str, _: usize) -> Option<Vec<rhema_detect::VectorHit>> {
        None
    }
    fn translations(&self) -> &[TranslationCode] {
        &[]
    }
    fn rarity(&self) -> &rhema_detect::Rarity {
        &self.1
    }
    fn prepare(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn the_verse_search_gets_ready_when_listening_starts_on_the_bible_page() {
    let count = Arc::new(AtomicUsize::new(0));
    let lazy = |n: &Arc<AtomicUsize>| Box::new(Lazy(n.clone(), rhema_detect::Rarity::default()));
    let ready = |n: &Arc<AtomicUsize>| n.load(Ordering::SeqCst);
    let mut handle = None;
    let mut r = rig_with(Arc::new(Puppet::default()), good_mic(), Some("test"), |l| {
        l.open(Arc::new(crate::demo::DemoBible::kjv()), Some(lazy(&count)));
        handle = Some(l.clone());
    });
    let listen = handle.unwrap();
    // A fuller Bible that arrives before anyone listens does not get ready either.
    let newer = Arc::new(AtomicUsize::new(0));
    listen.use_search(lazy(&newer));
    let page = |r: &mut Rig, p| {
        r.rt.update(|s, _| s.ui.product = p);
        settle(&mut r.rt);
    };
    page(&mut r, rhema_ui::Product::Songs);
    r.toggle();
    r.until("listening to songs", |s| s.core.run.is_some());
    r.quiet_moment();
    assert_eq!((ready(&count), ready(&newer)), (0, 0));
    r.toggle();
    r.until("the end", |s| s.core.run.is_none());

    page(&mut r, rhema_ui::Product::Bible);
    for _ in 0..2 {
        r.toggle();
        r.until("listening", |s| s.core.run.is_some());
        r.quiet_moment();
        assert_eq!((ready(&count), ready(&newer)), (0, 1), "once is enough");
        r.toggle();
        r.until("the end", |s| s.core.run.is_none());
    }
    // From then on a new one is ready before it is needed.
    listen.use_search(lazy(&count));
    r.until("the new one", |_| ready(&count) == 1);
}
