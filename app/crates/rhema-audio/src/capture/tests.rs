//! Capture actor tests against a scripted backend. Timings are shrunk; no microphone is used.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::device::HostKind;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Behaviour {
    /// Opens and delivers a tone.
    Deliver,
    /// Opens and delivers exact zeros.
    Zeros,
    /// Opens but never delivers.
    Mute,
    /// Open fails: busy.
    Busy,
    /// Opens, then the OS error callback fires at once.
    ErrorAfterOpen,
}

#[derive(Default)]
struct State {
    devices: Vec<(DeviceInfo, Behaviour)>,
    sinks: HashMap<String, (RawSink, Behaviour)>,
    opens: Vec<String>,
}

#[derive(Clone, Default)]
struct Fake {
    state: Arc<Mutex<State>>,
}

struct Guard {
    state: Arc<Mutex<State>>,
    id: String,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.state.lock().unwrap().sinks.remove(&self.id);
    }
}

fn info(id: &str, name: &str, default: bool) -> DeviceInfo {
    DeviceInfo {
        key: DeviceKey {
            host: HostKind::CoreAudio,
            stable_id: id.into(),
            name: name.into(),
            channels: 1,
        },
        sample_rate: 48_000,
        is_default: default,
    }
}

impl Fake {
    fn with(devices: &[(&str, &str, bool, Behaviour)]) -> Self {
        let f = Fake::default();
        for (id, name, default, b) in devices {
            f.add(id, name, *default, *b);
        }
        f
    }

    fn add(&self, id: &str, name: &str, default: bool, b: Behaviour) {
        self.state
            .lock()
            .unwrap()
            .devices
            .push((info(id, name, default), b));
    }

    /// Unplug: removes the device and fires its OS error callback.
    fn unplug(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        s.devices.retain(|(d, _)| d.key.stable_id != id);
        if let Some((sink, _)) = s.sinks.remove(id) {
            sink.error("device unplugged".into());
        }
    }

    fn open_count(&self, id: &str) -> usize {
        self.state
            .lock()
            .unwrap()
            .opens
            .iter()
            .filter(|o| *o == id)
            .count()
    }

    fn open_streams(&self) -> usize {
        self.state.lock().unwrap().sinks.len()
    }

    /// Pushes 10 ms buffers to every open stream until `stop` is set.
    fn spawn_feeder(&self, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
        let state = self.state.clone();
        std::thread::spawn(move || {
            let mut phase = 0usize;
            while !stop.load(Ordering::Relaxed) {
                let sinks: Vec<(RawSink, Behaviour)> =
                    state.lock().unwrap().sinks.values().cloned().collect();
                for (sink, b) in sinks {
                    match b {
                        Behaviour::Deliver => sink.send(
                            (0..480)
                                .map(|i| 0.3 * ((phase + i) as f32 * 0.0577).sin())
                                .collect(),
                        ),
                        Behaviour::Zeros => sink.send(vec![0.0; 480]),
                        Behaviour::Mute | Behaviour::Busy | Behaviour::ErrorAfterOpen => {}
                    }
                }
                phase += 480;
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    }
}

impl Backend for Fake {
    fn devices(&self) -> Result<Vec<DeviceInfo>, ListError> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .devices
            .iter()
            .map(|(d, _)| d.clone())
            .collect())
    }

    fn open(&self, key: &DeviceKey, sink: RawSink) -> Result<OpenedStream, OpenError> {
        let mut s = self.state.lock().unwrap();
        let Some((_, b)) = s
            .devices
            .iter()
            .find(|(d, _)| d.key.same_device(key))
            .cloned()
        else {
            return Err(OpenError::Missing);
        };
        if b == Behaviour::Busy {
            return Err(OpenError::Busy);
        }
        s.opens.push(key.stable_id.clone());
        if b == Behaviour::ErrorAfterOpen {
            sink.error("stream invalidated".into());
        }
        s.sinks.insert(key.stable_id.clone(), (sink, b));
        Ok(OpenedStream {
            format: StreamFormat {
                rate: 48_000,
                channels: 1,
            },
            guard: Box::new(Guard {
                state: self.state.clone(),
                id: key.stable_id.clone(),
            }),
        })
    }
}

fn fast() -> Timings {
    Timings {
        open_retry: Duration::from_millis(150),
        open_retry_interval: Duration::from_millis(20),
        no_frames: Duration::from_millis(100),
        probe_every: Duration::from_millis(80),
        rebuild_backoff: [100, 200, 400].map(Duration::from_millis).to_vec(),
        tick: Duration::from_millis(5),
        behind_window: Duration::from_secs(10),
        stop_timeout: Duration::from_secs(2),
    }
}

fn cfg(selected: Option<DeviceKey>) -> CaptureConfig {
    CaptureConfig {
        selected,
        timings: fast(),
        ..CaptureConfig::default()
    }
}

fn wait_for(
    events: &flume::Receiver<CaptureEvent>,
    within: Duration,
    pred: impl Fn(&CaptureEvent) -> bool,
) -> Option<CaptureEvent> {
    let deadline = Instant::now() + within;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match events.recv_timeout(left) {
            Ok(e) if pred(&e) => return Some(e),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

struct Feeder {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Feeder {
    fn new(fake: &Fake) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        Self {
            thread: Some(fake.spawn_feeder(stop.clone())),
            stop,
        }
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[test]
fn streams_frames_from_selected_device_and_stops_cleanly() {
    let fake = Fake::with(&[
        ("a", "Shure MV7", false, Behaviour::Deliver),
        ("b", "MacBook Pro Microphone", true, Behaviour::Deliver),
    ]);
    let _feed = Feeder::new(&fake);
    let capturer = Capturer::new(fake.clone());
    let handle = capturer
        .start(cfg(Some(info("a", "Shure MV7", false).key)))
        .unwrap();
    assert_eq!(handle.started_on().name(), "Shure MV7");
    let frames = handle.frames();
    let first = frames.recv_timeout(Duration::from_secs(2)).unwrap();
    let second = frames.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(second.seq, first.seq + 1);
    assert!(first.samples.iter().any(|s| *s != 0) || second.samples.iter().any(|s| *s != 0));
    assert!(matches!(
        capturer.start(cfg(None)),
        Err(CaptureError::AlreadyRunning)
    ));
    let events = handle.events();
    let t = Instant::now();
    handle.stop().unwrap();
    assert!(t.elapsed() < Duration::from_millis(500));
    assert!(!capturer.is_busy());
    assert_eq!(fake.open_streams(), 0, "stream dropped on stop");
    assert!(
        events
            .try_iter()
            .any(|e| e == CaptureEvent::Stopped(StopReason::Requested))
    );
    // A restart after stop works.
    let again = capturer.start(cfg(None)).unwrap();
    drop(again);
    assert!(!capturer.is_busy());
}

#[test]
fn missing_selected_device_falls_back_and_says_so() {
    let fake = Fake::with(&[("b", "MacBook Pro Microphone", true, Behaviour::Deliver)]);
    let capturer = Capturer::new(fake.clone());
    let t = Instant::now();
    let handle = capturer
        .start(cfg(Some(info("a", "Shure MV7", false).key)))
        .unwrap();
    assert!(
        t.elapsed() >= Duration::from_millis(150),
        "retried the selected device first"
    );
    assert_eq!(handle.started_on().name(), "MacBook Pro Microphone");
    let n = wait_for(&handle.events(), Duration::from_millis(200), |e| {
        matches!(e, CaptureEvent::Notice(AudioNotice::Switched { .. }))
    });
    assert_eq!(
        n,
        Some(CaptureEvent::Notice(AudioNotice::Switched {
            from: "Shure MV7".into(),
            to: "MacBook Pro Microphone".into(),
            reason: SwitchReason::Missing
        }))
    );
}

#[test]
fn busy_device_without_auto_switch_does_not_start() {
    let fake = Fake::with(&[
        ("a", "Shure MV7", false, Behaviour::Busy),
        ("b", "MacBook Pro Microphone", true, Behaviour::Deliver),
    ]);
    let capturer = Capturer::new(fake.clone());
    let mut c = cfg(Some(info("a", "Shure MV7", false).key));
    c.auto_switch = false;
    match capturer.start(c) {
        Err(CaptureError::DeviceUnavailable {
            device,
            reason,
            suggestion,
        }) => {
            assert_eq!(device, "Shure MV7");
            assert_eq!(reason, OpenError::Busy);
            assert_eq!(
                suggestion.map(|s| s.key.name),
                Some("MacBook Pro Microphone".to_owned())
            );
        }
        Err(e) => panic!("unexpected {e:?}"),
        Ok(_) => panic!("started"),
    }
    assert!(!capturer.is_busy(), "no thread left behind");
    assert_eq!(fake.open_streams(), 0, "no device left open");
}

#[test]
fn busy_device_with_auto_switch_reports_busy() {
    let fake = Fake::with(&[
        ("a", "Shure MV7", false, Behaviour::Busy),
        ("b", "MacBook Pro Microphone", true, Behaviour::Deliver),
    ]);
    let capturer = Capturer::new(fake);
    let handle = capturer
        .start(cfg(Some(info("a", "Shure MV7", false).key)))
        .unwrap();
    let n = wait_for(&handle.events(), Duration::from_millis(200), |e| {
        matches!(e, CaptureEvent::Notice(_))
    });
    assert!(matches!(
        n,
        Some(CaptureEvent::Notice(AudioNotice::Switched {
            reason: SwitchReason::Busy,
            ..
        }))
    ));
}

#[test]
fn no_device_at_all_fails() {
    let capturer = Capturer::new(Fake::default());
    assert!(matches!(
        capturer.start(cfg(None)),
        Err(CaptureError::NoInputDevice)
    ));
    assert!(!capturer.is_busy());
}

#[test]
fn name_only_match_is_announced() {
    let fake = Fake::with(&[("new-uid", "Shure MV7", false, Behaviour::Deliver)]);
    let capturer = Capturer::new(fake);
    let handle = capturer
        .start(cfg(Some(info("old-uid", "Shure MV7", false).key)))
        .unwrap();
    let n = wait_for(&handle.events(), Duration::from_millis(200), |e| {
        matches!(e, CaptureEvent::Notice(_))
    });
    assert_eq!(
        n,
        Some(CaptureEvent::Notice(AudioNotice::NameMatched {
            device: "Shure MV7".into()
        }))
    );
}

/// STT-05 / A3: unplug mid-run → retry, switch with a banner naming both; replug → switch back.
#[test]
fn lost_device_switches_and_returns() {
    let fake = Fake::with(&[
        ("a", "Shure MV7", false, Behaviour::Deliver),
        ("b", "MacBook Pro Microphone", true, Behaviour::Deliver),
    ]);
    let _feed = Feeder::new(&fake);
    let capturer = Capturer::new(fake.clone());
    let handle = capturer
        .start(cfg(Some(info("a", "Shure MV7", false).key)))
        .unwrap();
    let events = handle.events();
    let frames = handle.frames();
    frames.recv_timeout(Duration::from_secs(1)).unwrap();

    let t = Instant::now();
    fake.unplug("a");
    let lost = wait_for(&events, Duration::from_secs(1), |e| {
        matches!(e, CaptureEvent::SourceLost { .. })
    });
    assert!(lost.is_some());
    let switched = wait_for(&events, Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::Notice(AudioNotice::Switched { .. }))
    });
    assert_eq!(
        switched,
        Some(CaptureEvent::Notice(AudioNotice::Switched {
            from: "Shure MV7".into(),
            to: "MacBook Pro Microphone".into(),
            reason: SwitchReason::Lost
        }))
    );
    assert!(
        t.elapsed() >= Duration::from_millis(150),
        "retried for open_retry first"
    );
    // Frames keep flowing on the fallback.
    while frames.try_recv().is_ok() {}
    frames.recv_timeout(Duration::from_secs(1)).unwrap();

    fake.add("a", "Shure MV7", false, Behaviour::Deliver);
    let back = wait_for(&events, Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::Notice(AudioNotice::Returned { .. }))
    });
    assert_eq!(
        back,
        Some(CaptureEvent::Notice(AudioNotice::Returned {
            device: "Shure MV7".into()
        }))
    );
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        fake.open_streams(),
        1,
        "fallback stream closed after switching back"
    );
    drop(handle);
    assert_eq!(fake.open_streams(), 0);
}

/// STT-07: a device that opens but never delivers is rebuilt with growing pauses, not churned.
#[test]
fn watchdog_rebuilds_with_backoff() {
    let fake = Fake::with(&[("m", "Paused Mic", true, Behaviour::Mute)]);
    let capturer = Capturer::new(fake.clone());
    let handle = capturer.start(cfg(None)).unwrap();
    let events = handle.events();
    let mut rebuilt_at = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(1_300);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if let Ok(CaptureEvent::Rebuilt { total }) = events.recv_timeout(left) {
            rebuilt_at.push((total, Instant::now()));
        }
    }
    // no_frames 100 ms + backoff 100/200/400 → rebuilds near 200, 500, 1000 ms.
    assert!(
        (2..=4).contains(&rebuilt_at.len()),
        "{} rebuilds",
        rebuilt_at.len()
    );
    let gaps: Vec<Duration> = rebuilt_at.windows(2).map(|w| w[1].1 - w[0].1).collect();
    assert!(
        gaps.windows(2).all(|g| g[1] > g[0]),
        "gaps must grow: {gaps:?}"
    );
    assert_eq!(
        rebuilt_at.last().map(|r| r.0),
        Some(rebuilt_at.len() as u64)
    );
    assert!(fake.open_count("m") >= 3);
    // The meter says "no signal", never a stale value.
    let reading = wait_for(&events, Duration::from_millis(200), |e| {
        matches!(e, CaptureEvent::Level(_))
    });
    assert_eq!(reading, Some(CaptureEvent::Level(MeterReading::NoSignal)));
}

/// A5: a mic that delivers exact zeros raises "sending silence" within ~2 s.
#[test]
fn zeros_raise_sending_silence() {
    let fake = Fake::with(&[("z", "Denied Mic", true, Behaviour::Zeros)]);
    let _feed = Feeder::new(&fake);
    let capturer = Capturer::new(fake);
    let handle = capturer.start(cfg(None)).unwrap();
    let t = Instant::now();
    let n = wait_for(&handle.events(), Duration::from_secs(4), |e| {
        matches!(e, CaptureEvent::Notice(_))
    });
    assert_eq!(
        n,
        Some(CaptureEvent::Notice(AudioNotice::SendingSilence {
            device: "Denied Mic".into()
        }))
    );
    assert!(t.elapsed() < Duration::from_millis(3_000));
}

#[test]
fn meter_publishes_levels() {
    let fake = Fake::with(&[("a", "Mic", true, Behaviour::Deliver)]);
    let _feed = Feeder::new(&fake);
    let capturer = Capturer::new(fake);
    let handle = capturer.start(cfg(None)).unwrap();
    let level = wait_for(&handle.events(), Duration::from_secs(1), |e| {
        matches!(e, CaptureEvent::Level(MeterReading::Level(_)))
    });
    let Some(CaptureEvent::Level(MeterReading::Level(l))) = level else {
        panic!("no level")
    };
    assert!(l.rms_dbfs > -30.0 && l.rms_dbfs < 0.0, "{l:?}");
}

#[test]
fn test_mic_auto_stops_unless_adopted() {
    let fake = Fake::with(&[("a", "Mic", true, Behaviour::Deliver)]);
    let _feed = Feeder::new(&fake);
    let capturer = Capturer::new(fake);
    let mut c = cfg(None);
    c.auto_stop = Some(Duration::from_millis(200));
    let handle = capturer.start(c.clone()).unwrap();
    let stopped = wait_for(&handle.events(), Duration::from_secs(1), |e| {
        matches!(e, CaptureEvent::Stopped(_))
    });
    assert_eq!(stopped, Some(CaptureEvent::Stopped(StopReason::AutoStop)));
    drop(handle);

    // Transcription adopting the test cancels the limit.
    let handle = capturer.start(c).unwrap();
    handle.set_transcribing(true);
    let stopped = wait_for(&handle.events(), Duration::from_millis(500), |e| {
        matches!(e, CaptureEvent::Stopped(_))
    });
    assert_eq!(stopped, None);
    assert!(handle.is_running());
}

/// STT-05: a selected device that still opens but delivers nothing is replaced after the retry
/// window when a working fallback exists.
#[test]
fn silent_device_that_still_opens_falls_back() {
    let fake = Fake::with(&[
        ("a", "Shure MV7", false, Behaviour::Mute),
        ("b", "MacBook Pro Microphone", true, Behaviour::Deliver),
    ]);
    let _feed = Feeder::new(&fake);
    let capturer = Capturer::new(fake);
    let handle = capturer
        .start(cfg(Some(info("a", "Shure MV7", false).key)))
        .unwrap();
    let switched = wait_for(&handle.events(), Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::Notice(AudioNotice::Switched { .. }))
    });
    assert_eq!(
        switched,
        Some(CaptureEvent::Notice(AudioNotice::Switched {
            from: "Shure MV7".into(),
            to: "MacBook Pro Microphone".into(),
            reason: SwitchReason::Lost
        }))
    );
    handle
        .frames()
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
}

/// A device whose stream errors right after opening is rebuilt with backoff, not every tick.
#[test]
fn erroring_stream_is_not_rebuilt_every_tick() {
    let fake = Fake::with(&[("e", "Flaky", true, Behaviour::ErrorAfterOpen)]);
    let capturer = Capturer::new(fake.clone());
    let mut c = cfg(None);
    c.auto_switch = false;
    let handle = capturer.start(c).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    let opens = fake.open_count("e");
    assert!(opens <= 5, "{opens} opens in 600 ms");
    drop(handle);
}
