//! Memory the process is done with.
//!
//! macOS keeps large blocks a program has freed, in case it wants them again: after some pictures
//! of 8 MB each that was 77 MB held for nothing.

/// Give freed memory back to the system. Takes a few milliseconds at most; call it at rest.
pub fn give_back() {
    imp::give_back();
}

#[cfg(target_os = "macos")]
mod imp {
    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }

    #[allow(unsafe_code)]
    pub fn give_back() {
        // SAFETY: documented libSystem call, safe from any thread. Null = every zone, 0 = as much
        // as possible. It only releases blocks that are already free.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn give_back() {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_in_use_stays() {
        let kept = vec![7u8; 8 << 20];
        drop(vec![1u8; 8 << 20]);
        super::give_back();
        assert!(kept.iter().all(|b| *b == 7));
    }
}
