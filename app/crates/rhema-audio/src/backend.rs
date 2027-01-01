//! The OS audio seam. [`CpalBackend`] is the real one; tests drive the capture actor with a
//! scripted backend through the same trait.

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, SizedSample, SupportedBufferSize};

use crate::device::{DeviceInfo, DeviceKey, HostKind};

/// Native format of an opened stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub rate: u32,
    pub channels: u16,
}

/// An open OS stream. Dropping `guard` closes it; it is created and dropped on the capture
/// thread only (cpal streams are `!Send`, STT-06).
pub struct OpenedStream {
    pub format: StreamFormat,
    pub guard: Box<dyn Any>,
}

/// Why a device could not be opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("device not found")]
    Missing,
    #[error("device busy")]
    Busy,
    /// Named format the pipeline does not accept (STT-08), e.g. "unsupported sample format u8".
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Failed(String),
}

/// The device list could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("could not list audio devices: {0}")]
pub struct ListError(pub String);

/// Messages from an OS stream to the capture thread.
#[derive(Debug)]
pub(crate) enum StreamMsg {
    /// Interleaved samples converted to f32 in [−1, 1].
    Data { generation: u64, samples: Vec<f32> },
    /// The OS error callback fired.
    Error { generation: u64, detail: String },
    /// Some sound was missed, but the stream carries on.
    Glitch { generation: u64, detail: String },
}

/// Where a backend stream delivers audio. Cheap to clone; never blocks (a full queue drops the
/// buffer and counts it).
#[derive(Clone)]
pub struct RawSink {
    generation: u64,
    tx: flume::Sender<crate::capture::Msg>,
    dropped: Arc<AtomicU64>,
}

impl RawSink {
    pub(crate) fn new(
        generation: u64,
        tx: flume::Sender<crate::capture::Msg>,
        dropped: Arc<AtomicU64>,
    ) -> Self {
        Self {
            generation,
            tx,
            dropped,
        }
    }

    /// Delivers interleaved f32 samples. Never blocks.
    pub fn send(&self, samples: Vec<f32>) {
        let msg = crate::capture::Msg::Stream(StreamMsg::Data {
            generation: self.generation,
            samples,
        });
        if self.tx.try_send(msg).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Reports an OS stream error (device lost, invalidated, …).
    pub fn error(&self, detail: String) {
        let _ = self
            .tx
            .try_send(crate::capture::Msg::Stream(StreamMsg::Error {
                generation: self.generation,
                detail,
            }));
    }

    /// Reports that the OS missed a moment of sound, as a busy computer does. The stream is still
    /// open and must be left alone: opening it again would lose far more. If it does go quiet, the
    /// watchdog notices (STT-07).
    pub fn glitch(&self, detail: String) {
        let _ = self
            .tx
            .try_send(crate::capture::Msg::Stream(StreamMsg::Glitch {
                generation: self.generation,
                detail,
            }));
    }
}

/// Whether a stream that reported `kind` keeps delivering.
fn carries_on(kind: cpal::ErrorKind) -> bool {
    matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied)
}

/// OS audio access.
pub trait Backend: Send + Sync + 'static {
    /// Every input device the OS reports (STT-01).
    fn devices(&self) -> Result<Vec<DeviceInfo>, ListError>;
    /// Opens `key` and starts delivering audio to `sink`.
    fn open(&self, key: &DeviceKey, sink: RawSink) -> Result<OpenedStream, OpenError>;
}

/// cpal on the platform's default host (CoreAudio, WASAPI, ALSA/PipeWire).
#[derive(Debug, Clone, Copy, Default)]
pub struct CpalBackend;

impl CpalBackend {
    fn find(key: &DeviceKey) -> Result<cpal::Device, OpenError> {
        let host = cpal::default_host();
        let id: cpal::DeviceId = format!("{}:{}", key.host.name(), key.stable_id)
            .parse()
            .map_err(|_| OpenError::Missing)?;
        host.device_by_id(&id).ok_or(OpenError::Missing)
    }
}

impl Backend for CpalBackend {
    fn devices(&self) -> Result<Vec<DeviceInfo>, ListError> {
        let host = cpal::default_host();
        let default_id = host.default_input_device().and_then(|d| d.id().ok());
        let mut out = Vec::new();
        for device in host.input_devices().map_err(|e| ListError(e.to_string()))? {
            let Ok(id) = device.id() else { continue };
            let name = device
                .description()
                .map(|d| d.name().to_owned())
                .unwrap_or_else(|_| device.to_string());
            let config = match device.default_input_config() {
                Ok(c) => c,
                Err(e) => {
                    tracing::debug!(target: "audio", "skipping {name}: no input config ({e})");
                    continue;
                }
            };
            out.push(DeviceInfo {
                key: DeviceKey {
                    host: HostKind::from_name(&id.host().to_string()),
                    stable_id: id.id().to_owned(),
                    name,
                    channels: config.channels(),
                },
                sample_rate: config.sample_rate(),
                is_default: default_id.as_ref() == Some(&id),
            });
        }
        Ok(out)
    }

    fn open(&self, key: &DeviceKey, sink: RawSink) -> Result<OpenedStream, OpenError> {
        let device = Self::find(key)?;
        let supported = device.default_input_config().map_err(map_error)?;
        let format = StreamFormat {
            rate: supported.sample_rate(),
            channels: supported.channels(),
        };
        let mut config = supported.config();
        if cfg!(target_os = "linux") {
            config.buffer_size = often(format.rate, supported.buffer_size());
        }
        let stream = match supported.sample_format() {
            SampleFormat::I16 => build::<i16>(&device, config, sink),
            SampleFormat::U16 => build::<u16>(&device, config, sink),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, sink),
            SampleFormat::I32 => build::<i32>(&device, config, sink),
            SampleFormat::F32 => build::<f32>(&device, config, sink),
            other => {
                return Err(OpenError::Unsupported(format!(
                    "unsupported sample format {other} on {}",
                    key.name
                )));
            }
        }?;
        stream.play().map_err(map_error)?;
        Ok(OpenedStream {
            format,
            guard: Box::new(stream),
        })
    }
}

/// Sound 25 times a second. Left to itself, PulseAudio hands it over in lumps of more than a second,
/// and every verse would come that much later.
fn often(rate: u32, can: &SupportedBufferSize) -> BufferSize {
    match *can {
        SupportedBufferSize::Range { min, max } if min <= max => BufferSize::Fixed((rate / 25).clamp(min, max)),
        _ => BufferSize::Default,
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    sink: RawSink,
) -> Result<cpal::Stream, OpenError>
where
    T: SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    let err_sink = sink.clone();
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _info| sink.send(data.iter().map(|s| s.to_sample::<f32>()).collect()),
            move |e| {
                if carries_on(e.kind()) { err_sink.glitch(e.to_string()) } else { err_sink.error(e.to_string()) }
            },
            None,
        )
        .map_err(map_error)
}

fn map_error(e: cpal::Error) -> OpenError {
    match e.kind() {
        cpal::ErrorKind::DeviceNotAvailable => OpenError::Missing,
        cpal::ErrorKind::DeviceBusy => OpenError::Busy,
        _ => OpenError::Failed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use cpal::Sample;

    /// STT-08: every accepted format maps to f32 in [−1, 1].
    #[test]
    fn conversions_cover_accepted_formats() {
        assert_eq!(i16::MIN.to_sample::<f32>(), -1.0);
        assert_eq!(0i16.to_sample::<f32>(), 0.0);
        assert_eq!(32_768u16.to_sample::<f32>(), 0.0);
        assert_eq!(0u16.to_sample::<f32>(), -1.0);
        assert_eq!(i32::MIN.to_sample::<f32>(), -1.0);
        let max24 = cpal::I24::new(8_388_607).unwrap().to_sample::<f32>();
        assert!((max24 - 1.0).abs() < 1e-6);
        assert_eq!(cpal::I24::new(0).unwrap().to_sample::<f32>(), 0.0);
        assert_eq!(0.25f32.to_sample::<f32>(), 0.25);
    }

    #[test]
    fn sound_is_asked_for_often_and_never_outside_what_the_device_can_do() {
        use cpal::{BufferSize, SupportedBufferSize};
        let can = |min, max| super::often(48_000, &SupportedBufferSize::Range { min, max });
        assert_eq!(can(1, 1_000_000), BufferSize::Fixed(1_920));
        assert_eq!((can(4_096, 8_192), can(64, 1_024)), (BufferSize::Fixed(4_096), BufferSize::Fixed(1_024)));
        assert_eq!(super::often(48_000, &SupportedBufferSize::Unknown), BufferSize::Default);
    }

    #[test]
    fn only_a_missed_moment_of_sound_leaves_the_stream_open() {
        assert!(super::carries_on(cpal::ErrorKind::Xrun) && super::carries_on(cpal::ErrorKind::RealtimeDenied));
        for gone in [cpal::ErrorKind::DeviceNotAvailable, cpal::ErrorKind::StreamInvalidated, cpal::ErrorKind::DeviceBusy, cpal::ErrorKind::BackendError, cpal::ErrorKind::Other] {
            assert!(!super::carries_on(gone), "{gone:?}");
        }
    }
}
