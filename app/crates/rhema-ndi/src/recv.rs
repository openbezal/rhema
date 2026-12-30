//! Source discovery and a receiver, for the latency probe and end-to-end tests.

use std::ffi::{CStr, CString, c_void};
use std::ptr::NonNull;
use std::time::Duration;

use crate::ffi;
use crate::{NdiError, NdiRuntime};

/// A discovered NDI source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub name: String,
    pub url: String,
}

/// `NDIlib_find_instance_t`.
pub struct Finder {
    rt: &'static NdiRuntime,
    inst: NonNull<c_void>,
}

// SAFETY: owned by one thread at a time; no concurrent calls (`!Sync`).
#[allow(unsafe_code)]
unsafe impl Send for Finder {}

impl Finder {
    pub fn new(rt: &'static NdiRuntime, show_local: bool) -> Result<Finder, NdiError> {
        let settings = ffi::FindCreate { show_local_sources: show_local, p_groups: std::ptr::null(), p_extra_ips: std::ptr::null() };
        // SAFETY: settings outlive the call.
        #[allow(unsafe_code)]
        let raw = unsafe { (rt.api.find_create)(&settings) };
        Ok(Finder { rt, inst: NonNull::new(raw).ok_or(NdiError::FindCreateFailed)? })
    }

    /// Wait up to `wait` for the source list to change, then return the current list.
    pub fn sources(&mut self, wait: Duration) -> Vec<SourceInfo> {
        let ms = wait.as_millis().min(u32::MAX as u128) as u32;
        // SAFETY: live finder; the returned array is valid until the next call on this finder,
        // and is copied into owned strings before returning.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.find_wait)(self.inst.as_ptr(), ms);
            let mut n = 0u32;
            let list = (self.rt.api.find_sources)(self.inst.as_ptr(), &mut n);
            if list.is_null() {
                return Vec::new();
            }
            (0..n as usize)
                .map(|i| {
                    let s = *list.add(i);
                    SourceInfo { name: cstr_or_empty(s.p_ndi_name), url: cstr_or_empty(s.p_url_address) }
                })
                .collect()
        }
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: destroyed once by its owner.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.find_destroy)(self.inst.as_ptr())
        };
    }
}

/// # Safety
/// `p` must be null or a valid NUL-terminated string.
#[allow(unsafe_code)]
unsafe fn cstr_or_empty(p: *const std::ffi::c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: guaranteed by the caller.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// A captured video frame, copied out of SDK memory (RGBA/RGBX, tightly packed rows).
#[derive(Clone, Debug)]
pub struct ReceivedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub fourcc: [u8; 4],
    pub rate: (i32, i32),
    pub data: Vec<u8>,
    pub metadata: Option<String>,
}

/// `NDIlib_recv_instance_t` asking for RGBX/RGBA.
pub struct Receiver {
    rt: &'static NdiRuntime,
    inst: NonNull<c_void>,
}

// SAFETY: owned by one thread at a time; no concurrent calls (`!Sync`).
#[allow(unsafe_code)]
unsafe impl Send for Receiver {}

impl Receiver {
    pub fn connect(rt: &'static NdiRuntime, source: &SourceInfo, recv_name: &str) -> Result<Receiver, NdiError> {
        let bad = || NdiError::RecvCreateFailed(source.name.clone());
        let name = CString::new(source.name.as_str()).map_err(|_| bad())?;
        let url = CString::new(source.url.as_str()).map_err(|_| bad())?;
        let rname = CString::new(recv_name).map_err(|_| bad())?;
        let settings = ffi::RecvCreateV3 {
            source_to_connect_to: ffi::Source {
                p_ndi_name: name.as_ptr(),
                p_url_address: if source.url.is_empty() { std::ptr::null() } else { url.as_ptr() },
            },
            color_format: ffi::RECV_COLOR_RGBX_RGBA,
            bandwidth: ffi::RECV_BANDWIDTH_HIGHEST,
            allow_video_fields: false,
            p_ndi_recv_name: rname.as_ptr(),
        };
        // SAFETY: settings and strings outlive the call; the SDK copies them.
        #[allow(unsafe_code)]
        let raw = unsafe { (rt.api.recv_create)(&settings) };
        Ok(Receiver { rt, inst: NonNull::new(raw).ok_or_else(bad)? })
    }

    /// Wait up to `timeout` for a video frame.
    pub fn capture(&mut self, timeout: Duration) -> Option<ReceivedFrame> {
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        // SAFETY: live receiver; on a video frame the SDK owns `vf.p_data` / `vf.p_metadata`
        // until `recv_free_video`, and we copy both out before freeing.
        #[allow(unsafe_code)]
        unsafe {
            let mut vf: ffi::VideoFrameV2 = std::mem::zeroed();
            let kind = (self.rt.api.recv_capture)(self.inst.as_ptr(), &mut vf, std::ptr::null_mut(), std::ptr::null_mut(), ms);
            if kind != ffi::FRAME_TYPE_VIDEO {
                return None;
            }
            let ok = !vf.p_data.is_null() && vf.xres > 0 && vf.yres > 0 && vf.line_stride_in_bytes > 0;
            let out = ok.then(|| {
                let len = vf.line_stride_in_bytes as usize * vf.yres as usize;
                ReceivedFrame {
                    width: vf.xres as u32,
                    height: vf.yres as u32,
                    stride: vf.line_stride_in_bytes as u32,
                    fourcc: vf.fourcc.to_le_bytes(),
                    rate: (vf.frame_rate_n, vf.frame_rate_d),
                    data: std::slice::from_raw_parts(vf.p_data, len).to_vec(),
                    metadata: (!vf.p_metadata.is_null()).then(|| cstr_or_empty(vf.p_metadata)),
                }
            });
            (self.rt.api.recv_free_video)(self.inst.as_ptr(), &vf);
            out
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        // SAFETY: destroyed once by its owner.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.recv_destroy)(self.inst.as_ptr())
        };
    }
}
