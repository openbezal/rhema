//! The NDI transport for a paced output.

use rhema_ndi::{AlphaMode, FrameRate, NdiRuntime, PixelFormat, Sender, VideoFrame};

use crate::frame::Frame;
use crate::paced::VideoOut;

pub struct NdiOut {
    sender: Sender,
    rate: FrameRate,
}

impl NdiOut {
    /// Create the SDK sender. Runs on the output's own sender thread.
    pub fn create(rt: &'static NdiRuntime, name: &str, rate: FrameRate) -> Result<NdiOut, String> {
        let sender = Sender::create(rt, name, None).map_err(|e| e.to_string())?;
        Ok(NdiOut { sender, rate })
    }
}

impl VideoOut for NdiOut {
    fn send(&mut self, f: &Frame) -> Result<(), String> {
        // Opaque outputs advertise RGBX so receivers do not key; keyed outputs send RGBA with
        // the alpha the Look already converted to (straight by default, OUT-04).
        let format = if f.alpha == AlphaMode::None { PixelFormat::Rgbx } else { PixelFormat::Rgba };
        self.sender
            .send(&VideoFrame {
                width: f.width,
                height: f.height,
                format,
                rate: self.rate,
                data: &f.pixels,
                stride: 0,
                metadata: Some(&f.metadata),
            })
            .map_err(|e| e.to_string())
    }

    /// The SDK sets aside about 20 MB for each sender with its first picture.
    fn waits_for_receiver(&self) -> bool {
        true
    }

    fn connections(&mut self) -> Option<u32> {
        Some(self.sender.connections(0))
    }
}
