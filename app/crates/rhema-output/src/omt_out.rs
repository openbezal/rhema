//! The Open Media Transport (OMT) transport for a paced output (OUT-42).

use std::sync::Arc;

use rhema_ndi::{AlphaMode, FrameRate};
pub use rhema_omt::LoadOptions;
use rhema_omt::{Alpha, OmtRuntime, Sender, VideoFrame};

use crate::frame::Frame;
use crate::paced::VideoOut;
use crate::service::{OutputConfig, OutputKind};

pub struct OmtOut {
    sender: Sender,
    rate: FrameRate,
    /// The last frame's pixels and the same picture as BGRA, the only RGB order OMT takes. Most
    /// sends repeat the last frame.
    converted: Option<(Arc<[u8]>, Vec<u8>)>,
}

impl OmtOut {
    /// Create the source. Runs on the output's own sender thread.
    pub fn create(rt: &'static OmtRuntime, name: &str, rate: FrameRate) -> Result<OmtOut, String> {
        let sender = Sender::create(rt, name).map_err(|e| e.to_string())?;
        Ok(OmtOut { sender, rate, converted: None })
    }
}

impl VideoOut for OmtOut {
    fn send(&mut self, f: &Frame) -> Result<(), String> {
        let (last, mut bgra) = self.converted.take().unzip();
        if !last.is_some_and(|p| Arc::ptr_eq(&p, &f.pixels)) {
            let out = bgra.get_or_insert_default();
            out.clear();
            out.extend(f.pixels.as_chunks().0.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]));
        }
        let (_, bgra) = self.converted.insert((f.pixels.clone(), bgra.unwrap_or_default()));
        let frame = VideoFrame {
            width: f.width,
            height: f.height,
            fps: self.rate.fps(),
            alpha: match f.alpha {
                AlphaMode::None => Alpha::Opaque,
                AlphaMode::Straight => Alpha::Straight,
                AlphaMode::Premultiplied => Alpha::Premultiplied,
            },
            bgra,
            metadata: Some(&f.metadata),
        };
        self.sender.send(&frame).map(|_| ()).map_err(|e| e.to_string())
    }

    /// An estimate: OMT counts connections, and a receiver that also asks for sound opens two.
    fn connections(&mut self) -> Option<u32> {
        let n = self.sender.connections().div_ceil(2);
        if n == 0 {
            self.converted = None; // a copy is only worth keeping to send it again and again
        }
        Some(n)
    }
}

/// Sends to an OMT source called `name`. The libraries are loaded when the output starts; if they
/// are missing, the output reports it and nothing else is affected.
pub fn transport(name: &str, rate: FrameRate, runtime: LoadOptions) -> OutputKind {
    let source = name.to_owned();
    let factory = Arc::new(move || {
        let rt = rhema_omt::loader::load(&runtime).map_err(|e| e.to_string())?;
        Ok(Box::new(OmtOut::create(rt, &source, rate)?) as Box<dyn VideoOut>)
    });
    OutputKind::Paced { name: name.into(), rate, factory }
}

/// Ends OMT for this process, once every OMT output has stopped (OUT-44). Does nothing if OMT was
/// never used or an output is still sending.
pub fn close() {
    if let Some(rt) = rhema_omt::loader::get() {
        let _ = rt.shutdown();
    }
}

impl OutputConfig {
    pub fn omt(name: &str, rate: FrameRate, width: u32, height: u32, runtime: LoadOptions) -> Self {
        OutputConfig { kind: transport(name, rate, runtime), ..Self::ndi("", rate, width, height) }
    }
}
