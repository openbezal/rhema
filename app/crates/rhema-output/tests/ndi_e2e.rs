//! End-to-end NDI: compositor → paced sender → NDI → receiver in one process, with the local
//! runtime at `sdk/ndi/<os>/` (or `RHEMA_NDI_RUNTIME`). Run with
//! `cargo test -p rhema-output --release --test ndi_e2e -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Duration;

use rhema_ndi::{FrameRate, LoadOptions};
use rhema_output::probe::{SelfTest, percentile, self_test};

fn runtime() -> &'static rhema_ndi::NdiRuntime {
    // Tests only: the repo's SDK copy. Release builds resolve the runtime at run time (OUT-37).
    let repo = || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/ndi/macos/libndi.dylib");
    let local = std::env::var_os("RHEMA_NDI_RUNTIME").map_or_else(repo, PathBuf::from);
    let opts = LoadOptions { explicit: Some(local), ..Default::default() };
    rhema_ndi::loader::load(&opts).expect("NDI runtime")
}

#[test]
#[ignore = "needs the NDI runtime and a network stack; run explicitly"]
fn ndi_end_to_end_latency_and_final_clear() {
    // Before anything loads the runtime: a service that cannot find it reports why, and stops
    // reporting that once the runtime is loaded (it used to show the old failure forever).
    let lost = rhema_output::ServiceOptions { ndi: LoadOptions { explicit: Some("/nonexistent/libndi.dylib".into()), ..Default::default() }, ..Default::default() };
    let svc = rhema_output::OutputService::start(lost).unwrap();
    if rhema_ndi::loader::get().is_none() {
        svc.configure(rhema_output::OutputId(1), rhema_output::OutputConfig::ndi("Rhema Missing Runtime", FrameRate::Fps30, 64, 36)).unwrap();
        if rhema_ndi::loader::get().is_none() {
            assert!(svc.ndi_error().is_some_and(|e| e.contains("/nonexistent/libndi.dylib")), "{:?}", svc.ndi_error());
        }
    }
    let rt = runtime();
    assert_eq!(svc.ndi_error(), None, "a loaded runtime clears the earlier load failure");
    svc.shutdown();

    // A receiver dropped without stop() (an early error return) ends its thread.
    let rx = rhema_output::probe::ProbeReceiver::start(rt, "no such source anywhere").unwrap();
    let arrivals = rx.arrivals.clone();
    drop(rx);
    assert_eq!(std::sync::Arc::strong_count(&arrivals), 1, "the receiver thread was joined on drop");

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
