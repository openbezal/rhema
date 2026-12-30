//! End-to-end NDI: compositor → paced sender → NDI → receiver in one process, with the local
//! runtime at `sdk/ndi/<os>/` (or `RHEMA_NDI_RUNTIME`). Run with
//! `cargo test -p rhema-output --release --test ndi_e2e -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Duration;

use rhema_ndi::{FrameRate, LoadOptions};
use rhema_output::probe::{SelfTest, percentile, self_test};

fn runtime() -> &'static rhema_ndi::NdiRuntime {
    // Tests only: the repo's SDK copy. Release builds resolve the runtime at run time (OUT-37).
    let local = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/ndi/macos/libndi.dylib");
    let opts = LoadOptions { explicit: Some(local), ..Default::default() };
    rhema_ndi::loader::load(&opts).expect("NDI runtime")
}

#[test]
#[ignore = "needs the NDI runtime and a network stack; run explicitly"]
fn ndi_end_to_end_latency_and_final_clear() {
    let rt = runtime();
    for rate in [FrameRate::Fps60, FrameRate::Fps30, FrameRate::Fps25] {
        let opts = SelfTest { rate, warmup: 5, changes: 40, interval: None, ..SelfTest::default() };
        let r = self_test(rt, &opts).expect("self test");
        println!("{r}\n");
        assert_eq!(r.received, r.measured, "every revision arrives");
        assert!(r.final_is_clear && r.stale_after_clear == 0, "final frame is the Clear, never a stale one");
        assert_eq!(r.bad_rate_frames, 0, "exact N/1 rate metadata");
        assert_eq!(r.stamp_mismatches, 0, "stamp matches metadata revision");
        assert!(percentile(&r.latencies_ms, 0.95) < 250.0, "p95 within the OUT budget");
        assert!(percentile(&r.latencies_ms, 0.99) < 500.0, "p99 within the OUT budget");
        std::thread::sleep(Duration::from_millis(500));
    }
}
