//! NDI receiver latency probe (OUT-91).
//!
//! ```text
//! rhema-probe self-test [--lib PATH] [--fps 24|25|30|50|60] [--changes N] [--warmup N] [--interval-ms MS]
//!     Run compositor → paced NDI sender → NDI receiver in this process and report
//!     submit → receive latency per revision.
//! rhema-probe receive [--lib PATH] [--source NAME] [--seconds N]
//!     Receive from a running Rhema NDI output and report, per revision, the delay between the
//!     sender accepting the change (`t` in the frame metadata, host epoch ms) and arrival.
//!     Only meaningful when sender and probe share a clock (same host, or PTP/NTP < 2 ms).
//! ```
//! The NDI runtime is found at run time (`--lib`, `RHEMA_NDI_RUNTIME`, `NDI_RUNTIME_DIR_V6`,
//! system locations).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use rhema_ndi::{FrameRate, LoadOptions};
use rhema_output::probe::{ProbeReceiver, SelfTest, percentile, self_test};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).cloned()
}

fn usage() -> ! {
    eprintln!("usage: rhema-probe self-test|receive [--lib PATH] [--fps N] [--changes N] [--warmup N] [--interval-ms MS] [--source NAME] [--seconds N]");
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(mode) = args.first().cloned() else { usage() };
    let opts = LoadOptions { explicit: arg(&args, "--lib").map(PathBuf::from), ..Default::default() }.with_exe_dirs();
    let rt = match rhema_ndi::loader::load(&opts) {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    eprintln!("NDI runtime {} from {}", rt.version(), rt.path().display());
    match mode.as_str() {
        "self-test" => {
            let fps: u32 = arg(&args, "--fps").and_then(|v| v.parse().ok()).unwrap_or(30);
            let Some(rate) = FrameRate::from_fps(fps) else {
                eprintln!("unsupported fps {fps}: use 24, 25, 30, 50 or 60");
                std::process::exit(2)
            };
            let st = SelfTest {
                rate,
                changes: arg(&args, "--changes").and_then(|v| v.parse().ok()).unwrap_or(100),
                warmup: arg(&args, "--warmup").and_then(|v| v.parse().ok()).unwrap_or(10),
                interval: arg(&args, "--interval-ms").and_then(|v| v.parse().ok()).map(Duration::from_millis),
                ..SelfTest::default()
            };
            match self_test(rt, &st) {
                Ok(r) => {
                    println!("{r}");
                    let ok = r.received == r.measured && r.final_is_clear && r.stale_after_clear == 0 && r.bad_rate_frames == 0;
                    std::process::exit(if ok { 0 } else { 1 });
                }
                Err(e) => {
                    eprintln!("self-test failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "receive" => {
            let source = arg(&args, "--source").unwrap_or_else(|| "Rhema".into());
            let secs: u64 = arg(&args, "--seconds").and_then(|v| v.parse().ok()).unwrap_or(60);
            let rx = match ProbeReceiver::start(rt, &source) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            std::thread::sleep(Duration::from_secs(secs));
            let src = rx.source.lock().ok().and_then(|s| s.clone());
            let arrivals = rx.stop();
            let Some(src) = src else {
                eprintln!("no NDI source matching {source:?} found");
                std::process::exit(1);
            };
            let mut first: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
            for a in &arrivals {
                first.entry(a.revision).or_insert((a.sent_epoch_ms, a.epoch_ms));
            }
            let lat: Vec<f64> = first.values().filter(|(t, _)| *t > 0).map(|(t, r)| *r as f64 - *t as f64).collect();
            let rates: std::collections::BTreeSet<(i32, i32)> = arrivals.iter().map(|a| a.rate).collect();
            println!("source={:?} frames={} revisions={} rates={rates:?}", src.name, arrivals.len(), first.len());
            if lat.iter().any(|v| !v.is_finite() || *v < 0.0) {
                println!("warning: negative clock deltas; sender and probe clocks are not synchronised");
            }
            println!(
                "accept -> receive  p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
                percentile(&lat, 0.5),
                percentile(&lat, 0.95),
                percentile(&lat, 0.99),
                percentile(&lat, 1.0)
            );
        }
        _ => usage(),
    }
}
