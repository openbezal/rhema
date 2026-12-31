//! One OMT sender. Owned by exactly one thread (the output's paced sender thread), so no lock
//! is held around a frame. Dropping it withdraws the source from the network.

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::NonNull;
use std::time::Instant;

use crate::ffi::{self, MediaFrame};
use crate::loader::Lease;
use crate::{Alpha, OmtError, OmtRuntime};

/// The library silently drops smaller pictures.
pub const MIN_SIDE: u32 = 16;

/// A borrowed, tightly packed 8-bit BGRA frame for one synchronous send.
#[derive(Clone, Copy, Debug)]
pub struct VideoFrame<'a> {
    pub width: u32,
    pub height: u32,
    /// Whole frames per second, advertised as `fps/1`.
    pub fps: u32,
    pub alpha: Alpha,
    pub bgra: &'a [u8],
    /// Per-frame XML metadata.
    pub metadata: Option<&'a CStr>,
}

impl VideoFrame<'_> {
    /// `(stride, length)` in bytes, after checking that `bgra` really holds that many. The
    /// library reads exactly that much, so this check is what makes [`Sender::send`] sound.
    fn checked_size(&self) -> Result<(i32, i32), OmtError> {
        let side = MIN_SIDE..=16384;
        if !side.contains(&self.width) || !side.contains(&self.height) {
            return Err(OmtError::BadGeometry { width: self.width, height: self.height });
        }
        // At most 16384 × 16384 × 4 = 2^30, which fits a C int.
        let (stride, need) = (self.width * 4, self.width * 4 * self.height);
        if self.bgra.len() < need as usize {
            return Err(OmtError::BufferTooSmall { have: self.bgra.len(), need: need as usize });
        }
        Ok((stride as i32, need as i32))
    }
}

/// An `omt_send_t`.
pub struct Sender {
    rt: &'static OmtRuntime,
    inst: NonNull<c_void>,
    started: Instant,
    /// Released after `drop` has destroyed the instance.
    _lease: Lease,
}

// SAFETY: a send instance may be used from any thread; `Sender` is `!Sync` and owned by one
// thread at a time, so moving it between threads is sound.
#[allow(unsafe_code)]
unsafe impl Send for Sender {}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender").field("address", &self.address()).finish()
    }
}

impl Sender {
    /// Create a source that the network sees as `COMPUTER (name)`.
    pub fn create(rt: &'static OmtRuntime, name: &str) -> Result<Sender, OmtError> {
        let bad = || OmtError::BadName(name.to_owned());
        if name.is_empty() || name.len() > 253 {
            return Err(bad());
        }
        let cname = CString::new(name).map_err(|_| bad())?;
        let lease = rt.lease()?;
        // SAFETY: `cname` outlives the call; the library copies it.
        #[allow(unsafe_code)]
        let raw = unsafe { (rt.api.send_create)(cname.as_ptr(), ffi::QUALITY_DEFAULT) };
        let inst = NonNull::new(raw).ok_or_else(|| OmtError::CreateFailed(name.to_owned()))?;
        Ok(Sender { rt, inst, started: Instant::now(), _lease: lease })
    }

    /// The full name receivers list, `COMPUTER (name)`. The library shortens it to 63 characters.
    pub fn address(&self) -> String {
        let mut buf = [0u8; 1024];
        // SAFETY: live instance; `buf` is writable for the length given, and the library writes
        // a NUL-terminated string no longer than that.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.send_getaddress)(self.inst.as_ptr(), buf.as_mut_ptr().cast::<c_char>(), buf.len() as i32)
        };
        CStr::from_bytes_until_nul(&buf).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// Compress one frame and queue it for every receiver; the buffer only needs to live for
    /// this call. Returns the bytes queued: 0 with no receiver, or if every receiver is too slow
    /// and the library dropped the frame. It does not report which.
    pub fn send(&mut self, frame: &VideoFrame<'_>) -> Result<u32, OmtError> {
        let (stride, len) = frame.checked_size()?;
        let meta = frame.metadata.map(CStr::to_bytes_with_nul).filter(|m| m.len() <= 65536);
        let mut mf = MediaFrame {
            frame_type: ffi::FRAME_TYPE_VIDEO,
            // Units of 100 ns. Not -1, which would make the library pace as well.
            timestamp: (self.started.elapsed().as_nanos() / 100) as i64,
            codec: ffi::CODEC_BGRA,
            width: frame.width as i32,
            height: frame.height as i32,
            stride,
            flags: match frame.alpha {
                Alpha::Opaque => 0,
                Alpha::Straight => ffi::FLAG_ALPHA,
                Alpha::Premultiplied => ffi::FLAG_ALPHA | ffi::FLAG_PREMULTIPLIED,
            },
            frame_rate_n: frame.fps as i32,
            frame_rate_d: 1,
            aspect_ratio: frame.width as f32 / frame.height as f32,
            // The library does not write through these for sends.
            data: frame.bgra.as_ptr().cast_mut().cast(),
            data_length: len,
            frame_metadata: meta.map_or(std::ptr::null_mut(), |m| m.as_ptr().cast_mut().cast()),
            frame_metadata_length: meta.map_or(0, |m| m.len() as i32),
            ..MediaFrame::zeroed()
        };
        // SAFETY: live sender owned by `self` (`&mut` excludes concurrent calls); `mf` points
        // into `frame`, checked above to hold `len` bytes, and the library compresses into its
        // own buffer before returning, keeping no pointer.
        #[allow(unsafe_code)]
        let sent = unsafe { (self.rt.api.send)(self.inst.as_ptr(), &mut mf) };
        Ok(sent.max(0) as u32)
    }

    /// Open connections. A receiver uses one for video and usually a second one for audio.
    pub fn connections(&self) -> u32 {
        // SAFETY: live instance owned by `self`.
        #[allow(unsafe_code)]
        let n = unsafe { (self.rt.api.send_connections)(self.inst.as_ptr()) };
        n.max(0) as u32
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // SAFETY: destroyed exactly once, by its owner, after its last call returned.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.send_destroy)(self.inst.as_ptr())
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_checked_before_the_library_sees_them() {
        let px = vec![0u8; 16 * 16 * 4];
        let size = |width, height, bgra| VideoFrame { width, height, fps: 30, alpha: Alpha::Straight, bgra, metadata: None }.checked_size();
        assert_eq!(size(16, 16, &px), Ok((64, 1024)));
        assert_eq!(size(16, 17, &px), Err(OmtError::BufferTooSmall { have: 1024, need: 1088 }));
        for (w, h) in [(0, 0), (15, 16), (16, 15), (16385, 16), (u32::MAX, u32::MAX)] {
            assert_eq!(size(w, h, &px), Err(OmtError::BadGeometry { width: w, height: h }));
        }
    }
}
