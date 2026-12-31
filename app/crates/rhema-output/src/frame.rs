//! Composited frames and their revision.

use std::ffi::CString;
use std::sync::Arc;
use std::time::Instant;

use rhema_core::PresentRev;
use rhema_ndi::AlphaMode;

/// Monotonic per composite (ARCH §4 "Frame revision"). Sinks accept only `rev >= current`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FrameRev(pub u64);

/// Compositor-assigned id of a distinct Look (size, theme, alpha, …).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LookId(pub u32);

/// Why a picture differs from the one before it, when nothing was pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    /// Something new to show. Every sink must show it.
    #[default]
    None,
    /// The video behind the words has moved.
    Video,
    /// A step on the way of a fade; its last picture is `None`.
    Fade,
}

/// One composed picture, shared by every sink of its Look (`Arc<Frame>`).
#[derive(Clone, Debug)]
pub struct Frame {
    pub look: LookId,
    pub rev: FrameRev,
    pub present_rev: PresentRev,
    /// 0-based page and total pages of the Live content shown.
    pub page: u16,
    pub pages: u16,
    pub motion: Motion,
    /// Trace id of the input that caused this frame (OUT-18, OUT-90).
    pub trace: u64,
    pub width: u32,
    pub height: u32,
    /// Alpha already applied to `pixels` (converted once per Look, OUT-03).
    pub alpha: AlphaMode,
    /// Tightly packed RGBA8.
    pub pixels: Arc<[u8]>,
    /// When the submit that produced this frame was accepted by the service.
    pub accepted_at: Instant,
    /// When the pixels were ready.
    pub ready_at: Instant,
    /// Host epoch milliseconds when the submit was accepted (for the probe across processes).
    pub accepted_epoch_ms: u64,
    pub render_us: u32,
    /// `<rhema-frame …/>` per-frame NDI metadata.
    pub metadata: CString,
}

impl Frame {
    pub fn metadata_xml(look: LookId, rev: FrameRev, present: PresentRev, page: u16, pages: u16, trace: u64, epoch_ms: u64) -> CString {
        let s = format!(
            r#"<rhema-frame look="{}" revision="{}" present="{}" page="{}/{}" trace="{}" t="{}"/>"#,
            look.0,
            rev.0,
            present.0,
            page + 1,
            pages.max(1),
            trace,
            epoch_ms
        );
        CString::new(s).unwrap_or_default()
    }

    /// RGBA at `(x, y)`.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let p = self.pixels.get(i..i + 4)?;
        Some([p[0], p[1], p[2], p[3]])
    }
}

/// Parse a `<rhema-frame …/>` attribute (for the probe and tests).
pub fn metadata_attr<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=\"");
    let start = xml.find(&pat)? + pat.len();
    let end = xml.get(start..)?.find('"')? + start;
    xml.get(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_round_trips() {
        let m = Frame::metadata_xml(LookId(2), FrameRev(41), PresentRev(7), 1, 3, 99, 1_700_000_000_123);
        let s = m.to_str().unwrap();
        assert_eq!(metadata_attr(s, "revision"), Some("41"));
        assert_eq!(metadata_attr(s, "page"), Some("2/3"));
        assert_eq!(metadata_attr(s, "trace"), Some("99"));
        assert_eq!(metadata_attr(s, "t"), Some("1700000000123"));
        assert_eq!(metadata_attr(s, "nope"), None);
    }
}
