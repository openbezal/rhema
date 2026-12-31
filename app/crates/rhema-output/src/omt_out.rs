//! The Open Media Transport (OMT) transport for a paced output. A prototype: nothing in the app
//! offers it yet, and the OMT libraries are not shipped.

use std::sync::Arc;

use rhema_ndi::{AlphaMode, FrameRate};
use rhema_omt::{Alpha, LoadOptions, OmtRuntime, Sender, VideoFrame};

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
        Some(self.sender.connections().div_ceil(2))
    }
}

impl OutputConfig {
    /// An OMT source called `name`. The libraries are loaded when the output starts; if they are
    /// missing, the output reports it and nothing else is affected.
    pub fn omt(name: &str, rate: FrameRate, width: u32, height: u32, runtime: LoadOptions) -> Self {
        let source = name.to_owned();
        let factory = Arc::new(move || {
            let rt = rhema_omt::loader::load(&runtime).map_err(|e| e.to_string())?;
            Ok(Box::new(OmtOut::create(rt, &source, rate)?) as Box<dyn VideoOut>)
        });
        OutputConfig { kind: OutputKind::Paced { name: name.into(), rate, factory }, ..Self::ndi("", rate, width, height) }
    }
}
