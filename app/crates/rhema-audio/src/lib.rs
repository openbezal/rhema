//! Input devices, capture, 16 kHz resampling, levels and silence detection (`05-transcription-audio.md` §1.1).
//!
//! Pipeline (STT-11): convert → channel select/mix → resample → gain → 20 ms frames → clamp to
//! i16 → meter, quiet detector and provider. Every time constant is in milliseconds.

pub mod backend;
pub mod capture;
pub mod channel;
pub mod device;
pub mod meter;
pub mod pipeline;
pub mod queue;
pub mod quiet;
pub mod resample;
pub mod testing;

pub use backend::{
    Backend, CpalBackend, ListError, OpenError, OpenedStream, RawSink, StreamFormat,
};
pub use capture::{
    AudioNotice, CaptureConfig, CaptureError, CaptureEvent, CaptureHandle, Capturer, NoticeKind,
    StopReason, SwitchReason, TEST_MIC_LIMIT, Timings,
};
pub use channel::ChannelMode;
pub use device::{DeviceInfo, DeviceKey, HostKind, SelectionMatch, fallback_order, match_saved};
pub use meter::{AudioLevel, LevelMeter, MeterReading};
pub use pipeline::Pipeline;
pub use quiet::{QuietChange, QuietDetector};
pub use resample::Resampler;

/// Output sample rate for every provider.
pub const OUTPUT_RATE: u32 = 16_000;
/// Frame length in ms.
pub const FRAME_MS: u32 = 20;
/// Samples per 20 ms frame at 16 kHz.
pub const FRAME_SAMPLES: usize = 320;

/// 20 ms of 16 kHz mono audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// Frame index since capture start; monotonic across device switches.
    pub seq: u64,
    pub samples: [i16; FRAME_SAMPLES],
    /// Every raw input sample behind this frame was exactly 0 (permission-denied mics).
    pub digital_silence: bool,
}

impl Frame {
    /// Little-endian linear16 bytes, as Deepgram expects.
    pub fn to_le_bytes(&self) -> [u8; FRAME_SAMPLES * 2] {
        let mut out = [0u8; FRAME_SAMPLES * 2];
        for (dst, s) in out.as_chunks_mut::<2>().0.iter_mut().zip(self.samples) {
            *dst = s.to_le_bytes();
        }
        out
    }

    /// A frame of exact zeros.
    pub fn silent(seq: u64) -> Self {
        Self {
            seq,
            samples: [0; FRAME_SAMPLES],
            digital_silence: true,
        }
    }
}
