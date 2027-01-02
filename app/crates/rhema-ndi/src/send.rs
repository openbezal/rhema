//! One NDI sender. Owned by exactly one thread (the output's paced sender thread), so no lock
//! is ever held around an SDK call (OUT-34). Dropping it calls `NDIlib_send_destroy`.

use std::ffi::{CString, c_void};
use std::ptr::NonNull;

use crate::ffi;
use crate::{NdiError, NdiRuntime};

/// Exact integer frame rates, advertised as `N/1` (OUT-31). 25/50 included for PAL regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum FrameRate {
    Fps24,
    Fps25,
    #[default]
    Fps30,
    Fps50,
    Fps60,
}

impl FrameRate {
    pub const ALL: [FrameRate; 5] = [Self::Fps24, Self::Fps25, Self::Fps30, Self::Fps50, Self::Fps60];

    /// Frames per second.
    pub const fn fps(self) -> u32 {
        match self {
            Self::Fps24 => 24,
            Self::Fps25 => 25,
            Self::Fps30 => 30,
            Self::Fps50 => 50,
            Self::Fps60 => 60,
        }
    }
    /// `(numerator, denominator)` as sent in frame metadata: always `N/1`.
    pub const fn ratio(self) -> (i32, i32) {
        (self.fps() as i32, 1)
    }
    /// Period in nanoseconds (`1e9 / N`, rounded).
    pub const fn period_ns(self) -> u64 {
        (1_000_000_000 + self.fps() as u64 / 2) / self.fps() as u64
    }
    pub fn from_fps(fps: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.fps() == fps)
    }
}

/// Pixel layout of a frame handed to the SDK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// RGBA with (straight or premultiplied) alpha.
    Rgba,
    /// RGBA whose alpha byte is ignored by receivers (opaque outputs).
    Rgbx,
    Bgra,
    Bgrx,
}

impl PixelFormat {
    fn fourcc(self) -> u32 {
        match self {
            Self::Rgba => ffi::FOURCC_RGBA,
            Self::Rgbx => ffi::FOURCC_RGBX,
            Self::Bgra => ffi::FOURCC_BGRA,
            Self::Bgrx => ffi::FOURCC_BGRX,
        }
    }
}

/// A borrowed frame for one synchronous send.
#[derive(Clone, Copy, Debug)]
pub struct VideoFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub rate: FrameRate,
    pub data: &'a [u8],
    /// Bytes per row; `0` means tightly packed (`width * 4`).
    pub stride: u32,
    /// Per-frame XML metadata (OUT-18), e.g. `<rhema-frame revision="3"/>`.
    pub metadata: Option<&'a std::ffi::CStr>,
}

impl VideoFrame<'_> {
    /// The line stride the SDK will be given, after checking that the frame geometry is sane
    /// and that `data` really holds `stride * height` bytes. The SDK reads exactly that much
    /// from `data`, so this check is what makes [`Sender::send`] sound.
    fn checked_stride(&self) -> Result<i32, NdiError> {
        if self.width == 0 || self.height == 0 || self.width > 16384 || self.height > 16384 {
            return Err(NdiError::BadGeometry { width: self.width, height: self.height });
        }
        let stride = if self.stride == 0 { self.width * 4 } else { self.stride };
        // The SDK's stride is a C `int`: a larger value would wrap negative and make it read
        // *backwards* from `data`, out of bounds.
        let Ok(c_stride) = i32::try_from(stride) else {
            return Err(NdiError::BadGeometry { width: self.width, height: self.height });
        };
        let need = stride as usize * self.height as usize;
        if self.data.len() < need || stride < self.width * 4 {
            return Err(NdiError::BufferTooSmall { have: self.data.len(), need });
        }
        Ok(c_stride)
    }
}

/// An `NDIlib_send_instance_t`.
pub struct Sender {
    rt: &'static NdiRuntime,
    inst: NonNull<c_void>,
    name: String,
}

// SAFETY: an NDI send instance may be used from any thread as long as calls are not concurrent;
// `Sender` is `!Sync` and owned by one thread at a time, so moving it between threads is sound.
#[allow(unsafe_code)]
unsafe impl Send for Sender {}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sender").field("name", &self.name).finish()
    }
}

impl Sender {
    /// Create a sender advertised as `name`. `clock_video` is off: the caller paces.
    pub fn create(rt: &'static NdiRuntime, name: &str, groups: Option<&str>) -> Result<Sender, NdiError> {
        if name.is_empty() || name.len() > 253 {
            return Err(NdiError::BadName(name.to_owned()));
        }
        let cname = CString::new(name).map_err(|_| NdiError::BadName(name.to_owned()))?;
        let cgroups = groups.map(CString::new).transpose().map_err(|_| NdiError::BadName(name.to_owned()))?;
        let settings = ffi::SendCreate {
            p_ndi_name: cname.as_ptr(),
            p_groups: cgroups.as_ref().map_or(std::ptr::null(), |g| g.as_ptr()),
            clock_video: false,
            clock_audio: false,
        };
        // SAFETY: `settings` and the strings it points to outlive the call; the SDK copies them.
        #[allow(unsafe_code)]
        let raw = unsafe { (rt.api.send_create)(&settings) };
        let inst = NonNull::new(raw).ok_or_else(|| NdiError::CreateFailed(name.to_owned()))?;
        Ok(Sender { rt, inst, name: name.to_owned() })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Send one frame synchronously; the buffer only needs to live for this call.
    pub fn send(&mut self, frame: &VideoFrame<'_>) -> Result<(), NdiError> {
        let stride = frame.checked_stride()?;
        let (n, d) = frame.rate.ratio();
        let vf = ffi::VideoFrameV2 {
            xres: frame.width as i32,
            yres: frame.height as i32,
            fourcc: frame.format.fourcc(),
            frame_rate_n: n,
            frame_rate_d: d,
            picture_aspect_ratio: frame.width as f32 / frame.height as f32,
            frame_format_type: ffi::FRAME_FORMAT_PROGRESSIVE,
            timecode: ffi::TIMECODE_SYNTHESIZE,
            // The SDK takes `uint8_t*` but does not write through it for sends.
            p_data: frame.data.as_ptr().cast_mut(),
            line_stride_in_bytes: stride,
            p_metadata: frame.metadata.map_or(std::ptr::null(), |m| m.as_ptr()),
            timestamp: 0,
        };
        // SAFETY: `inst` is a live sender owned by `self` (`&mut` excludes concurrent calls);
        // `vf` points into `frame.data`, checked above to hold `stride * height` bytes, and the
        // synchronous v2 call does not retain the buffer after returning.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.send_video)(self.inst.as_ptr(), &vf)
        };
        Ok(())
    }

    /// Number of connected receivers, waiting up to `timeout_ms` for at least one.
    pub fn connections(&self, timeout_ms: u32) -> u32 {
        // SAFETY: live instance owned by `self`.
        #[allow(unsafe_code)]
        let n = unsafe { (self.rt.api.send_connections)(self.inst.as_ptr(), timeout_ms) };
        n.max(0) as u32
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // SAFETY: destroyed exactly once, by its owner, after its last send returned.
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
    fn rates_are_exact_integers() {
        for r in FrameRate::ALL {
            assert_eq!(r.ratio().1, 1, "{r:?} must be N/1");
            assert_eq!(FrameRate::from_fps(r.fps()), Some(r));
        }
        assert_eq!(FrameRate::Fps30.period_ns(), 33_333_333);
        assert_eq!(FrameRate::Fps60.period_ns(), 16_666_667);
        assert_eq!(FrameRate::Fps25.period_ns(), 40_000_000);
        assert_eq!(FrameRate::from_fps(29), None);
    }

    fn frame(width: u32, height: u32, stride: u32, data: &[u8]) -> VideoFrame<'_> {
        VideoFrame { width, height, format: PixelFormat::Rgba, rate: FrameRate::Fps30, data, stride, metadata: None }
    }

    #[test]
    fn frames_are_checked_before_the_sdk_sees_them() {
        let px = [0u8; 16];
        assert_eq!(frame(2, 2, 0, &px).checked_stride(), Ok(8));
        assert_eq!(frame(1, 2, 8, &px).checked_stride(), Ok(8), "padded rows are fine");
        assert!(matches!(frame(0, 0, 0, &px).checked_stride(), Err(NdiError::BadGeometry { .. })));
        assert!(matches!(frame(0, 2, 0, &px).checked_stride(), Err(NdiError::BadGeometry { .. })));
        assert!(matches!(frame(20000, 1, 0, &px).checked_stride(), Err(NdiError::BadGeometry { .. })));
        assert!(matches!(frame(2, 3, 0, &px).checked_stride(), Err(NdiError::BufferTooSmall { have: 16, need: 24 })));
        assert!(matches!(frame(2, 2, 4, &px).checked_stride(), Err(NdiError::BufferTooSmall { .. })), "stride below one row");
        assert!(matches!(frame(2, 2, 0, &[]).checked_stride(), Err(NdiError::BufferTooSmall { .. })));
    }

    /// A stride above `i32::MAX` used to be cast to a negative C `int`, which makes the SDK
    /// walk backwards out of the buffer. The buffer must really be that big for the old length
    /// check to pass, so this uses a lazily-zeroed 2 GiB allocation that is never touched.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_stride_that_overflows_a_c_int_is_refused() {
        let stride = i32::MAX as u32 + 1;
        let big = vec![0u8; stride as usize];
        let f = frame(1, 1, stride, &big);
        assert!(matches!(f.checked_stride(), Err(NdiError::BadGeometry { .. })), "got {:?}", f.checked_stride());
    }
}
