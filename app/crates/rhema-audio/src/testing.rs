//! A scripted audio backend for tests here and in crates that capture through this one. No
//! microphone is ever opened.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::capture::Timings;
use crate::{
    Backend, DeviceInfo, DeviceKey, HostKind, ListError, OpenError, OpenedStream, RawSink,
    StreamFormat,
};

/// What a scripted device does when it is opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Behaviour {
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

/// A [`Backend`] whose devices do what they are told. Clones share the same devices.
#[derive(Clone, Default)]
pub struct ScriptedBackend {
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

/// A mono 48 kHz input device.
pub fn info(id: &str, name: &str, default: bool) -> DeviceInfo {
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

impl ScriptedBackend {
    /// Devices as (id, name, is the default, behaviour).
    pub fn with(devices: &[(&str, &str, bool, Behaviour)]) -> Self {
        let f = ScriptedBackend::default();
        for (id, name, default, b) in devices {
            f.add(id, name, *default, *b);
        }
        f
    }

    pub fn add(&self, id: &str, name: &str, default: bool, b: Behaviour) {
        self.state
            .lock()
            .unwrap()
            .devices
            .push((info(id, name, default), b));
    }

    /// Unplug: removes the device and fires its OS error callback.
    pub fn unplug(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        s.devices.retain(|(d, _)| d.key.stable_id != id);
        if let Some((sink, _)) = s.sinks.remove(id) {
            sink.error("device unplugged".into());
        }
    }

    /// The OS reports that it missed a moment of sound; the device stays.
    pub fn glitch(&self, id: &str) {
        if let Some((sink, _)) = self.state.lock().unwrap().sinks.get(id) {
            sink.glitch("a buffer overrun".into());
        }
    }

    /// Times device `id` was opened.
    pub fn open_count(&self, id: &str) -> usize {
        self.state
            .lock()
            .unwrap()
            .opens
            .iter()
            .filter(|o| *o == id)
            .count()
    }

    /// Streams open right now.
    pub fn open_streams(&self) -> usize {
        self.state.lock().unwrap().sinks.len()
    }

    /// Pushes 10 ms buffers to every open stream until `stop` is set.
    pub fn spawn_feeder(&self, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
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

impl Backend for ScriptedBackend {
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

/// [`Timings`] shrunk for tests.
pub fn fast_timings() -> Timings {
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
