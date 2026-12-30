//! Minimal runtime-loaded NDI bindings for the spike (only what we call).
#![allow(non_camel_case_types, dead_code)]
use std::ffi::{CString, c_char, c_void};
use libloading::Library;

#[repr(C)] pub struct SendCreate { pub name: *const c_char, pub groups: *const c_char, pub clock_video: bool, pub clock_audio: bool }
#[repr(C)] pub struct FindCreate { pub show_local: bool, pub groups: *const c_char, pub extra_ips: *const c_char }
#[repr(C)] #[derive(Clone, Copy)] pub struct Source { pub name: *const c_char, pub url: *const c_char }
#[repr(C)] pub struct RecvCreate { pub source: Source, pub color_format: i32, pub bandwidth: i32, pub allow_fields: bool, pub name: *const c_char }
#[repr(C)] pub struct VideoFrame {
    pub xres: i32, pub yres: i32, pub fourcc: u32, pub fr_n: i32, pub fr_d: i32, pub aspect: f32,
    pub format: i32, pub timecode: i64, pub data: *mut u8, pub stride: i32, pub metadata: *const c_char, pub timestamp: i64,
}
pub const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 { (a as u32) | (b as u32) << 8 | (c as u32) << 16 | (d as u32) << 24 }
pub const RGBA: u32 = fourcc(b'R', b'G', b'B', b'A');
pub const PROGRESSIVE: i32 = 1;
pub const FRAME_VIDEO: i32 = 1;
pub const RECV_RGBX_RGBA: i32 = 2;
pub const BW_HIGHEST: i32 = 100;
pub const TC_SYNTH: i64 = i64::MAX;

pub struct Ndi {
    _lib: Library,
    pub initialize: unsafe extern "C" fn() -> bool,
    pub send_create: unsafe extern "C" fn(*const SendCreate) -> *mut c_void,
    pub send_video: unsafe extern "C" fn(*mut c_void, *const VideoFrame),
    pub send_destroy: unsafe extern "C" fn(*mut c_void),
    pub find_create: unsafe extern "C" fn(*const FindCreate) -> *mut c_void,
    pub find_wait: unsafe extern "C" fn(*mut c_void, u32) -> bool,
    pub find_sources: unsafe extern "C" fn(*mut c_void, *mut u32) -> *const Source,
    pub find_destroy: unsafe extern "C" fn(*mut c_void),
    pub recv_create: unsafe extern "C" fn(*const RecvCreate) -> *mut c_void,
    pub recv_capture: unsafe extern "C" fn(*mut c_void, *mut VideoFrame, *mut c_void, *mut c_void, u32) -> i32,
    pub recv_free_video: unsafe extern "C" fn(*mut c_void, *const VideoFrame),
    pub recv_destroy: unsafe extern "C" fn(*mut c_void),
}
unsafe impl Send for Ndi {}
unsafe impl Sync for Ndi {}

impl Ndi {
    pub fn load(path: &str) -> Result<Self, String> {
        unsafe {
            let lib = Library::new(path).map_err(|e| e.to_string())?;
            macro_rules! sym { ($n:literal) => { *lib.get($n).map_err(|e| format!("{}: {e}", String::from_utf8_lossy($n)))? } }
            let n = Ndi {
                initialize: sym!(b"NDIlib_initialize"), send_create: sym!(b"NDIlib_send_create"),
                send_video: sym!(b"NDIlib_send_send_video_v2"), send_destroy: sym!(b"NDIlib_send_destroy"),
                find_create: sym!(b"NDIlib_find_create_v2"), find_wait: sym!(b"NDIlib_find_wait_for_sources"),
                find_sources: sym!(b"NDIlib_find_get_current_sources"), find_destroy: sym!(b"NDIlib_find_destroy"),
                recv_create: sym!(b"NDIlib_recv_create_v3"), recv_capture: sym!(b"NDIlib_recv_capture_v2"),
                recv_free_video: sym!(b"NDIlib_recv_free_video_v2"), recv_destroy: sym!(b"NDIlib_recv_destroy"),
                _lib: lib,
            };
            if !(n.initialize)() { return Err("NDIlib_initialize returned false (CPU unsupported?)".into()); }
            Ok(n)
        }
    }
}
pub fn cstr(s: &str) -> CString { CString::new(s).unwrap() }
