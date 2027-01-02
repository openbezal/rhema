//! The microphone as Settings shows it: the list, the operator's choice, and the level test
//! (STT-17). Listening always comes first: starting it closes a test.

use std::sync::Arc;

use rhema_audio::{
    Backend, CaptureConfig, CaptureEvent, ChannelMode, DeviceInfo, DeviceKey, HostKind,
    MeterReading, StopReason, TEST_MIC_LIMIT,
};
use rhema_stt::RunToken;
use rhema_ui::AppState;
use rhema_ui::data::{self, DataEvent};
use rhema_ui::listening::Meter;
use rhema_ui::settings::{Channel, MicChoice, MicInfo, MicOptions, MicTest};

use super::engine::{Engine, apply_options, close_mic, loudness};
use super::wording;

/// What Settings asks for, apart from starting and stopping. Answered while listening too.
pub enum Side {
    Microphones,
    Test(Test),
    CheckKey,
}

pub struct Test {
    pub token: RunToken,
    pub meter: Meter,
}

/// A device's name in saved settings: "coreaudio:UID".
fn id_of(k: &DeviceKey) -> String {
    format!("{}:{}", k.host.name(), k.stable_id)
}

fn key_of(c: &MicChoice) -> DeviceKey {
    let (host, stable_id) = c.id.split_once(':').unwrap_or(("", ""));
    // Without an id only the name can match, which the audio service does and says so.
    DeviceKey {
        host: HostKind::from_name(host),
        stable_id: stable_id.to_owned(),
        name: c.name.clone(),
        channels: 0,
    }
}

fn channel(c: Channel) -> ChannelMode {
    match c {
        Channel::Auto => ChannelMode::Auto,
        Channel::Left => ChannelMode::Fixed(1),
        Channel::Right => ChannelMode::Fixed(2),
        Channel::Both => ChannelMode::Mix,
    }
}

/// `base` with the operator's choices.
pub fn capture(base: &CaptureConfig, m: &MicOptions) -> CaptureConfig {
    CaptureConfig {
        selected: m.device.as_ref().map(key_of),
        auto_switch: m.auto_switch,
        channel_mode: channel(m.channel),
        gain_db: gain_db(m),
        ..base.clone()
    }
}

pub fn gain_db(m: &MicOptions) -> f32 {
    f32::from(m.gain) / 10.0
}

pub fn channel_mode(m: &MicOptions) -> ChannelMode {
    channel(m.channel)
}

fn info(d: &DeviceInfo) -> MicInfo {
    MicInfo {
        id: id_of(&d.key),
        name: d.key.name.clone(),
        channels: d.key.channels,
        is_default: d.is_default,
    }
}

impl<B: Backend> Engine<B> {
    pub async fn serve_settings(self: Arc<Self>, asked: flume::Receiver<Side>) {
        while let Ok(side) = asked.recv_async().await {
            let engine = self.clone();
            match side {
                Side::Microphones => drop(tokio::spawn(engine.list())),
                Side::Test(t) => drop(tokio::spawn(engine.test(t))),
                Side::CheckKey => drop(tokio::spawn(engine.check_key())),
            }
        }
    }

    fn tell(&self, ev: DataEvent) {
        self.desk.update(move |s, tx| data::receive(s, ev, tx));
    }

    async fn list(self: Arc<Self>) {
        let engine = self.clone();
        let found = tokio::task::spawn_blocking(move || engine.capturer.devices()).await;
        let list = match found {
            Ok(Ok(l)) => Ok(l.iter().map(info).collect()),
            Ok(Err(e)) => {
                tracing::warn!(target: "listen", "microphones could not be listed: {e}");
                Err("The list of microphones could not be read.".to_owned())
            }
            Err(_) => Err("The list of microphones could not be read.".to_owned()),
        };
        self.tell(DataEvent::Microphones(list));
    }

    async fn check_key(self: Arc<Self>) {
        let engine = self.clone();
        // The password store may stop to ask the operator.
        let key = tokio::task::spawn_blocking(move || (engine.key)())
            .await
            .ok()
            .flatten();
        let r = match key {
            None => Err(wording::NO_KEY.to_owned()),
            Some(k) => self.provider.check_key(k).await.map_err(|f| {
                tracing::info!(target: "listen", "key check: {f}");
                wording::key_check(&f)
            }),
        };
        self.tell(DataEvent::KeyChecked(r));
    }

    /// One level test, until its token is cancelled or a minute has passed.
    async fn test(self: Arc<Self>, t: Test) {
        let id = t.token.run.0;
        let show = |test: MicTest| {
            self.desk.update(move |s: &mut AppState, _| {
                if s.ui.settings.test_id == id {
                    s.ui.settings.test = test;
                }
            });
        };
        // The one before it, or a listening run that is ending, still has the microphone.
        let _mine = tokio::select! {
            m = self.mic_free.lock() => m,
            () = t.token.cancelled() => return,
        };
        if t.token.is_cancelled() {
            return;
        }
        let mut options = self.options.clone();
        let cfg = CaptureConfig {
            transcribing: false,
            auto_stop: Some(TEST_MIC_LIMIT),
            ..capture(&self.capture, &options.borrow_and_update())
        };
        let engine = self.clone();
        let opened = tokio::task::spawn_blocking(move || engine.capturer.start(cfg)).await;
        let mic = match opened {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => {
                tracing::info!(target: "listen", "microphone test: {e}");
                return show(MicTest::Failed(wording::test_error(&e)));
            }
            Err(_) => return show(MicTest::Failed(wording::TEST_ENDED.into())),
        };
        show(MicTest::On(mic.started_on().key.name.clone()));
        let events = mic.events();
        let after = loop {
            tokio::select! {
                () = t.token.cancelled() => break MicTest::Off,
                Ok(()) = options.changed() => {
                    apply_options(&mic, &options.borrow_and_update());
                }
                e = events.recv_async() => match e {
                    Ok(CaptureEvent::Level(MeterReading::Level(l))) => t.meter.set(loudness(l.rms_dbfs)),
                    Ok(CaptureEvent::Level(MeterReading::NoSignal)) => t.meter.set(0.0),
                    Ok(CaptureEvent::SourceActive { device, .. }) => show(MicTest::On(device.key.name)),
                    Ok(CaptureEvent::Notice(n)) => {
                        let note = wording::notice(&n);
                        self.desk.update(move |s: &mut AppState, _| {
                            if s.ui.settings.test_id == id {
                                s.ui.settings.test_note = Some(note);
                            }
                        });
                    }
                    Ok(CaptureEvent::NoticeCleared(_)) => self.desk.update(move |s: &mut AppState, _| {
                        if s.ui.settings.test_id == id {
                            s.ui.settings.test_note = None;
                        }
                    }),
                    Ok(CaptureEvent::Stopped(StopReason::AutoStop)) => {
                        break MicTest::Failed("The test stops by itself after a minute.".into());
                    }
                    Ok(CaptureEvent::Stopped(_)) | Err(_) => break MicTest::Failed(wording::TEST_ENDED.into()),
                    Ok(_) => {}
                }
            }
        };
        close_mic(mic).await;
        t.meter.set(0.0);
        show(after);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_microphone_is_the_same_device_again() {
        let key = DeviceKey {
            host: HostKind::CoreAudio,
            stable_id: "USB:1:2".into(),
            name: "Pulpit".into(),
            channels: 2,
        };
        let saved = MicChoice {
            id: id_of(&key),
            name: key.name.clone(),
        };
        assert!(key_of(&saved).same_device(&key));
        // Only a name was saved: never taken for some device with an empty id.
        let by_name = key_of(&MicChoice {
            id: String::new(),
            name: "Pulpit".into(),
        });
        assert!(!by_name.same_device(&key));
        assert_eq!(by_name.name, "Pulpit");
    }
}
