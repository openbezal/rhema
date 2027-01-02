//! Raw libomt ABI: only the structs and entry points Rhema calls, laid out as in `libomt.h`
//! 1.0.0.19 (MIT, <https://github.com/openmediatransport/libomt>).

use std::ffi::{c_char, c_int, c_void};

/// `OMTMediaFrame`. Must be zeroed before use: see [`MediaFrame::zeroed`].
#[repr(C)]
pub struct MediaFrame {
    pub frame_type: c_int,
    pub timestamp: i64,
    pub codec: c_int,
    pub width: c_int,
    pub height: c_int,
    pub stride: c_int,
    pub flags: c_int,
    pub frame_rate_n: c_int,
    pub frame_rate_d: c_int,
    pub aspect_ratio: f32,
    pub color_space: c_int,
    pub sample_rate: c_int,
    pub channels: c_int,
    pub samples_per_channel: c_int,
    pub data: *mut c_void,
    pub data_length: c_int,
    pub compressed_data: *mut c_void,
    pub compressed_length: c_int,
    pub frame_metadata: *mut c_void,
    pub frame_metadata_length: c_int,
}

impl MediaFrame {
    pub const fn zeroed() -> Self {
        MediaFrame {
            frame_type: 0,
            timestamp: 0,
            codec: 0,
            width: 0,
            height: 0,
            stride: 0,
            flags: 0,
            frame_rate_n: 0,
            frame_rate_d: 0,
            aspect_ratio: 0.0,
            color_space: 0,
            sample_rate: 0,
            channels: 0,
            samples_per_channel: 0,
            data: std::ptr::null_mut(),
            data_length: 0,
            compressed_data: std::ptr::null_mut(),
            compressed_length: 0,
            frame_metadata: std::ptr::null_mut(),
            frame_metadata_length: 0,
        }
    }
}

pub const FRAME_TYPE_VIDEO: c_int = 2;
pub const CODEC_BGRA: c_int = i32::from_le_bytes(*b"BGRA");
pub const FLAG_ALPHA: c_int = 2;
pub const FLAG_PREMULTIPLIED: c_int = 4;
/// Medium unless a receiver asks for another quality.
pub const QUALITY_DEFAULT: c_int = 0;
pub const PREFER_BGRA: c_int = 2;
pub const RECEIVE_FLAGS_NONE: c_int = 0;

pub type FnSendCreate = unsafe extern "C" fn(*const c_char, c_int) -> *mut c_void;
pub type FnDestroy = unsafe extern "C" fn(*mut c_void);
pub type FnSend = unsafe extern "C" fn(*mut c_void, *mut MediaFrame) -> c_int;
pub type FnSendConnections = unsafe extern "C" fn(*mut c_void) -> c_int;
pub type FnSendGetAddress = unsafe extern "C" fn(*mut c_void, *mut c_char, c_int) -> c_int;
pub type FnReceiveCreate = unsafe extern "C" fn(*const c_char, c_int, c_int, c_int) -> *mut c_void;
pub type FnReceive = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> *mut MediaFrame;
pub type FnGetAddresses = unsafe extern "C" fn(*mut c_int) -> *mut *mut c_char;
pub type FnSetLoggingFilename = unsafe extern "C" fn(*const c_char);
pub type FnShutdown = unsafe extern "C" fn();

/// Function table resolved from the runtime library. The library itself is kept alive by
/// [`crate::OmtRuntime`] for the life of the process.
pub struct Api {
    pub send_create: FnSendCreate,
    pub send_destroy: FnDestroy,
    pub send: FnSend,
    pub send_connections: FnSendConnections,
    pub send_getaddress: FnSendGetAddress,
    pub receive_create: FnReceiveCreate,
    pub receive_destroy: FnDestroy,
    pub receive: FnReceive,
    pub getaddresses: FnGetAddresses,
    pub shutdown: FnShutdown,
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// Offsets printed by a C program that includes the official `libomt.h`.
    #[test]
    fn media_frame_matches_the_c_layout() {
        assert_eq!(size_of::<MediaFrame>(), 112);
        assert_eq!(offset_of!(MediaFrame, timestamp), 8);
        assert_eq!(offset_of!(MediaFrame, codec), 16);
        assert_eq!(offset_of!(MediaFrame, flags), 32);
        assert_eq!(offset_of!(MediaFrame, frame_rate_n), 36);
        assert_eq!(offset_of!(MediaFrame, aspect_ratio), 44);
        assert_eq!(offset_of!(MediaFrame, color_space), 48);
        assert_eq!(offset_of!(MediaFrame, samples_per_channel), 60);
        assert_eq!(offset_of!(MediaFrame, data), 64);
        assert_eq!(offset_of!(MediaFrame, data_length), 72);
        assert_eq!(offset_of!(MediaFrame, compressed_data), 80);
        assert_eq!(offset_of!(MediaFrame, compressed_length), 88);
        assert_eq!(offset_of!(MediaFrame, frame_metadata), 96);
        assert_eq!(offset_of!(MediaFrame, frame_metadata_length), 104);
        assert_eq!(CODEC_BGRA, 0x4152_4742);
    }
}
