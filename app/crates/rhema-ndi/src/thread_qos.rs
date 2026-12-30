//! Scheduling class for paced sender threads.
//!
//! macOS coalesces long sleeps on default-QoS threads, which showed up as ~1.8 ms send-interval
//! jitter at 25/30 fps in spike S2. Pacing threads opt into `QOS_CLASS_USER_INTERACTIVE`.
//! On Windows, Rust's `thread::sleep` already uses a high-resolution waitable timer (Rust ≥ 1.75),
//! so no extra call is needed there; other platforms are a no-op.

/// Raise the calling thread to the interactive scheduling class. Returns whether it changed.
pub fn raise_current_thread() -> bool {
    imp::raise()
}

#[cfg(target_os = "macos")]
mod imp {
    const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    }

    #[allow(unsafe_code)]
    pub fn raise() -> bool {
        // SAFETY: documented libSystem call that only affects the calling thread.
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) == 0 }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn raise() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn raising_does_not_fail_on_a_fresh_thread() {
        let ok = std::thread::spawn(super::raise_current_thread).join().unwrap();
        if cfg!(target_os = "macos") {
            assert!(ok);
        }
    }
}
