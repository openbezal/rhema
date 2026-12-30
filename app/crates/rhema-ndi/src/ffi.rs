//! Raw NDI 6 ABI: only the structs and entry points Rhema calls, laid out as in
//! `sdk/ndi/include/Processing.NDI.structs.h` and friends.
#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_void};

#[repr(C)]
pub struct SendCreate {
    pub p_ndi_name: *const c_char,
    pub p_groups: *const c_char,
    pub clock_video: bool,
    pub clock_audio: bool,
}

#[repr(C)]
pub struct FindCreate {
    pub show_local_sources: bool,
    pub p_groups: *const c_char,
    pub p_extra_ips: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    pub p_ndi_name: *const c_char,
    /// Union of `p_url_address` / `p_ip_address` in the SDK.
    pub p_url_address: *const c_char,
}

#[repr(C)]
pub struct RecvCreateV3 {
    pub source_to_connect_to: Source,
    pub color_format: i32,
    pub bandwidth: i32,
    pub allow_video_fields: bool,
    pub p_ndi_recv_name: *const c_char,
}

#[repr(C)]
pub struct VideoFrameV2 {
    pub xres: i32,
    pub yres: i32,
    pub fourcc: u32,
    pub frame_rate_n: i32,
    pub frame_rate_d: i32,
    pub picture_aspect_ratio: f32,
    pub frame_format_type: i32,
    pub timecode: i64,
    pub p_data: *mut u8,
    /// Union of `line_stride_in_bytes` / `data_size_in_bytes`.
    pub line_stride_in_bytes: i32,
    pub p_metadata: *const c_char,
    pub timestamp: i64,
}

pub const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    (a as u32) | ((b as u32) << 8) | ((c as u32) << 16) | ((d as u32) << 24)
}

pub const FOURCC_RGBA: u32 = fourcc(b'R', b'G', b'B', b'A');
pub const FOURCC_RGBX: u32 = fourcc(b'R', b'G', b'B', b'X');
pub const FOURCC_BGRA: u32 = fourcc(b'B', b'G', b'R', b'A');
pub const FOURCC_BGRX: u32 = fourcc(b'B', b'G', b'R', b'X');
pub const FRAME_FORMAT_PROGRESSIVE: i32 = 1;
pub const FRAME_TYPE_VIDEO: i32 = 1;
pub const RECV_COLOR_RGBX_RGBA: i32 = 2;
pub const RECV_BANDWIDTH_HIGHEST: i32 = 100;
pub const TIMECODE_SYNTHESIZE: i64 = i64::MAX;

pub type FnInitialize = unsafe extern "C" fn() -> bool;
pub type FnVersion = unsafe extern "C" fn() -> *const c_char;
pub type FnSendCreate = unsafe extern "C" fn(*const SendCreate) -> *mut c_void;
pub type FnSendDestroy = unsafe extern "C" fn(*mut c_void);
pub type FnSendVideo = unsafe extern "C" fn(*mut c_void, *const VideoFrameV2);
pub type FnSendConnections = unsafe extern "C" fn(*mut c_void, u32) -> i32;
pub type FnFindCreate = unsafe extern "C" fn(*const FindCreate) -> *mut c_void;
pub type FnFindWait = unsafe extern "C" fn(*mut c_void, u32) -> bool;
pub type FnFindSources = unsafe extern "C" fn(*mut c_void, *mut u32) -> *const Source;
pub type FnFindDestroy = unsafe extern "C" fn(*mut c_void);
pub type FnRecvCreate = unsafe extern "C" fn(*const RecvCreateV3) -> *mut c_void;
pub type FnRecvCapture = unsafe extern "C" fn(*mut c_void, *mut VideoFrameV2, *mut c_void, *mut c_void, u32) -> i32;
pub type FnRecvFreeVideo = unsafe extern "C" fn(*mut c_void, *const VideoFrameV2);
pub type FnRecvDestroy = unsafe extern "C" fn(*mut c_void);

/// Function table resolved from the runtime library. The library itself is kept alive by
/// [`crate::NdiRuntime`] for the life of the process.
pub struct Api {
    pub version: FnVersion,
    pub send_create: FnSendCreate,
    pub send_destroy: FnSendDestroy,
    pub send_video: FnSendVideo,
    pub send_connections: FnSendConnections,
    pub find_create: FnFindCreate,
    pub find_wait: FnFindWait,
    pub find_sources: FnFindSources,
    pub find_destroy: FnFindDestroy,
    pub recv_create: FnRecvCreate,
    pub recv_capture: FnRecvCapture,
    pub recv_free_video: FnRecvFreeVideo,
    pub recv_destroy: FnRecvDestroy,
}
