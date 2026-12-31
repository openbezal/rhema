//! Source discovery and a receiver, for end-to-end tests.

use std::ffi::{CStr, CString, c_int, c_void};
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::Duration;

use crate::ffi;
use crate::loader::Lease;
use crate::{Alpha, OmtError, OmtRuntime};

/// Full names of the known sources, `COMPUTER (name)`: this process's own at once, those of
/// others as the network answers. The first call starts the search.
pub fn sources(rt: &'static OmtRuntime) -> Result<Vec<String>, OmtError> {
    /// The returned array lives until the next call from anywhere in the process.
    static CALL: Mutex<()> = Mutex::new(());
    let _lease = rt.lease()?;
    let _one = CALL.lock().unwrap_or_else(|p| p.into_inner());
    let mut n: c_int = 0;
    // SAFETY: `CALL` keeps the array alive until it has been copied into owned strings; it holds
    // `n` NUL-terminated strings.
    #[allow(unsafe_code)]
    let names = unsafe {
        let list = (rt.api.getaddresses)(&mut n);
        let count = if list.is_null() { 0 } else { n.max(0) as usize };
        (0..count)
            .map(|i| *list.add(i))
            .filter(|p| !p.is_null())
            .map(|p| CStr::from_ptr(p).to_string_lossy().into_owned())
            .collect()
    };
    Ok(names)
}

/// A received frame, copied out of the library: tightly packed BGRA.
#[derive(Clone, Debug)]
pub struct ReceivedFrame {
    pub width: u32,
    pub height: u32,
    pub fps: (i32, i32),
    pub alpha: Alpha,
    pub bgra: Vec<u8>,
    pub metadata: String,
}

/// An `omt_receive_t` for video only.
pub struct Receiver {
    rt: &'static OmtRuntime,
    inst: NonNull<c_void>,
    /// Released after `drop` has destroyed the instance.
    _lease: Lease,
}

// SAFETY: owned by one thread at a time; no concurrent calls (`!Sync`).
#[allow(unsafe_code)]
unsafe impl Send for Receiver {}

impl Receiver {
    /// Connect to a full source name, or to `omt://host:port`. It keeps trying in the background.
    pub fn connect(rt: &'static OmtRuntime, address: &str) -> Result<Receiver, OmtError> {
        let caddr = CString::new(address).map_err(|_| OmtError::BadName(address.to_owned()))?;
        let lease = rt.lease()?;
        // SAFETY: `caddr` outlives the call; the library copies it.
        #[allow(unsafe_code)]
        let raw = unsafe { (rt.api.receive_create)(caddr.as_ptr(), ffi::FRAME_TYPE_VIDEO, ffi::PREFER_BGRA, ffi::RECEIVE_FLAGS_NONE) };
        let inst = NonNull::new(raw).ok_or_else(|| OmtError::RecvCreateFailed(address.to_owned()))?;
        Ok(Receiver { rt, inst, _lease: lease })
    }

    /// The next video frame, or `None` if none came within `wait`.
    pub fn next_frame(&mut self, wait: Duration) -> Option<ReceivedFrame> {
        let ms = wait.as_millis().min(i32::MAX as u128) as c_int;
        // SAFETY: live receiver; the frame and its buffers stay valid until the next call on
        // this instance, which `&mut self` excludes, and are copied before returning. The slice
        // lengths are the ones the library reports.
        #[allow(unsafe_code)]
        unsafe {
            let f = (self.rt.api.receive)(self.inst.as_ptr(), ffi::FRAME_TYPE_VIDEO, ms).as_ref()?;
            if f.codec != ffi::CODEC_BGRA || f.data.is_null() || f.stride <= 0 || f.width <= 0 || f.height <= 0 {
                return None;
            }
            let data = std::slice::from_raw_parts(f.data.cast::<u8>(), f.data_length.max(0) as usize);
            let row = f.width as usize * 4;
            let bgra: Vec<u8> = data.chunks(f.stride as usize).take(f.height as usize).filter_map(|r| r.get(..row)).flatten().copied().collect();
            let meta = if f.frame_metadata.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(f.frame_metadata.cast::<u8>(), f.frame_metadata_length.max(0) as usize)
            };
            Some(ReceivedFrame {
                width: f.width as u32,
                height: f.height as u32,
                fps: (f.frame_rate_n, f.frame_rate_d),
                alpha: match (f.flags & ffi::FLAG_ALPHA != 0, f.flags & ffi::FLAG_PREMULTIPLIED != 0) {
                    (false, _) => Alpha::Opaque,
                    (true, false) => Alpha::Straight,
                    (true, true) => Alpha::Premultiplied,
                },
                bgra,
                metadata: String::from_utf8_lossy(meta).trim_end_matches('\0').to_owned(),
            })
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        // SAFETY: destroyed once by its owner, after its last call returned.
        #[allow(unsafe_code)]
        unsafe {
            (self.rt.api.receive_destroy)(self.inst.as_ptr())
        };
    }
}
