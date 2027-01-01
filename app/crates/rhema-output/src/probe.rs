//! NDI latency probe (OUT-91, ARCH §10): a real NDI receiver records when each program
//! revision arrives, decoding the per-frame `<rhema-frame/>` metadata and the 16-bit block stamp.
//! Used by `tools/rhema-probe` and the ignored end-to-end test.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rhema_core::{ClearMode, Live, LiveContent, LiveVerse, OutputId, Passage, PassageRef, PresentRev, ProgramState, TranslationCode};
use rhema_ndi::{Finder, FrameRate, NdiRuntime, Receiver, SourceInfo};

use crate::frame::metadata_attr;
use crate::service::{OutputConfig, OutputService, ServiceOptions};

/// One received frame's facts.
#[derive(Clone, Debug)]
pub struct Arrival {
    pub at: Instant,
    pub epoch_ms: u64,
    pub present: u64,
    pub revision: u64,
    /// Host epoch ms at which the sender accepted the submit (`t` attribute).
    pub sent_epoch_ms: u64,
    pub stamp: Option<u16>,
    pub rate: (i32, i32),
}

/// Receives from the first source whose name contains `needle`, recording arrivals.
pub struct ProbeReceiver {
    stop: Arc<AtomicBool>,
    pub arrivals: Arc<Mutex<Vec<Arrival>>>,
    pub source: Arc<Mutex<Option<SourceInfo>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl ProbeReceiver {
    pub fn start(rt: &'static NdiRuntime, needle: &str) -> Result<ProbeReceiver, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let arrivals: Arc<Mutex<Vec<Arrival>>> = Arc::default();
        let source: Arc<Mutex<Option<SourceInfo>>> = Arc::default();
        let (s, a, src, needle) = (stop.clone(), arrivals.clone(), source.clone(), needle.to_owned());
        let handle = std::thread::Builder::new()
            .name("rhema-probe-recv".into())
            .spawn(move || {
                let Ok(mut finder) = Finder::new(rt, true) else { return };
                let found = loop {
                    if s.load(Relaxed) {
                        return;
                    }
                    if let Some(f) = finder.sources(Duration::from_millis(500)).into_iter().find(|x| x.name.contains(&needle)) {
                        break f;
                    }
                };
                drop(finder);
                *src.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
                let Ok(mut recv) = Receiver::connect(rt, &found, "Rhema Probe Receiver") else { return };
                while !s.load(Relaxed) {
                    let Some(f) = recv.capture(Duration::from_millis(100)) else { continue };
                    let at = Instant::now();
                    let meta = f.metadata.clone().unwrap_or_default();
                    let num = |k: &str| metadata_attr(&meta, k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    let stamp = rhema_program::decode_stamp(&f.data, f.stride as usize, f.height);
                    a.lock().unwrap_or_else(|e| e.into_inner()).push(Arrival {
                        at,
                        epoch_ms: epoch_ms(),
                        present: num("present"),
                        revision: num("revision"),
                        sent_epoch_ms: num("t"),
                        stamp,
                        rate: f.rate,
                    });
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(ProbeReceiver { stop, arrivals, source, handle: Some(handle) })
    }

    pub fn stop(mut self) -> Vec<Arrival> {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        std::mem::take(&mut *self.arrivals.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for ProbeReceiver {
    /// Dropping without [`stop`](Self::stop) (an early error return) still ends the receiver
    /// thread; it used to keep polling NDI for the rest of the process.
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Percentile (nearest rank) of an unsorted slice; NaN when empty.
pub fn percentile(v: &[f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f64 * q).round() as usize]
}

/// Self-test options.
#[derive(Clone, Debug)]
pub struct SelfTest {
    pub rate: FrameRate,
    pub width: u32,
    pub height: u32,
    pub warmup: usize,
    pub changes: usize,
    /// Interval between changes; `None` = irregular 250–700 ms (as spike S2).
    pub interval: Option<Duration>,
}

impl Default for SelfTest {
    fn default() -> Self {
        SelfTest { rate: FrameRate::Fps30, width: 1920, height: 1080, warmup: 10, changes: 100, interval: None }
    }
}

/// Self-test results.
#[derive(Clone, Debug)]
pub struct Report {
    pub fps: u32,
    pub measured: usize,
    pub received: usize,
    pub latencies_ms: Vec<f64>,
    pub connect_s: f64,
    pub stamp_mismatches: usize,
    pub bad_rate_frames: usize,
    pub final_is_clear: bool,
    pub stale_after_clear: usize,
    pub render_us_last: u64,
}

impl Report {
    /// Whether the run passes OUT-91: every revision arrived, the picture matched its metadata
    /// (stamp), the rate was exact `N/1`, and nothing stale followed the final Clear.
    pub fn passed(&self) -> bool {
        self.measured > 0
            && self.received == self.measured
            && self.stamp_mismatches == 0
            && self.bad_rate_frames == 0
            && self.final_is_clear
            && self.stale_after_clear == 0
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let l = &self.latencies_ms;
        writeln!(f, "fps={} measured={} received={} missing={} connect={:.1}s", self.fps, self.measured, self.received, self.measured - self.received, self.connect_s)?;
        writeln!(
            f,
            "submit -> NDI receiver  p50={:.1}ms p95={:.1}ms p99={:.1}ms max={:.1}ms",
            percentile(l, 0.5),
            percentile(l, 0.95),
            percentile(l, 0.99),
            percentile(l, 1.0)
        )?;
        write!(
            f,
            "stamp mismatches={} non-N/1 frames={} final frame is Clear={} stale frames after Clear={}",
            self.stamp_mismatches, self.bad_rate_frames, self.final_is_clear, self.stale_after_clear
        )
    }
}

fn verse_state(rev: u64) -> Arc<ProgramState> {
    let v = PassageRef::new(43, 3, 16).expect("John 3:16 is canonical");
    let text = format!("For God so loved the world, that he gave his only begotten Son ({rev}).");
    Arc::new(ProgramState {
        live: Live {
            rev: PresentRev(rev),
            content: LiveContent::Scripture {
                passage: Passage::verse(v),
                book: None,
                primary: TranslationCode::new("KJV").expect("valid code"),
                secondary: None,
                verses: vec![LiveVerse { verse: v, primary: text.into(), secondary: None }],
            },
            by_operator: true,
        },
        on_air: true,
        black: false,
        desk: rhema_core::Desk::Bible, other: None,
    })
}

/// Run the full path in one process: OutputService (compositor + paced NDI sender) → NDI →
/// receiver. Latency is measured from `submit` to the first received frame of that revision.
pub fn self_test(rt: &'static NdiRuntime, opts: &SelfTest) -> Result<Report, String> {
    let name = format!("Rhema Probe {}", std::process::id());
    let svc = OutputService::start(ServiceOptions::default()).map_err(|e| e.to_string())?;
    let cfg = OutputConfig { stamp: true, ..OutputConfig::ndi(&name, opts.rate, opts.width, opts.height) };
    svc.configure(OutputId(1), cfg).map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    svc.submit(verse_state(1));
    let rx = ProbeReceiver::start(rt, &name)?;
    while rx.arrivals.lock().map_or(0, |a| a.len()) == 0 {
        if t0.elapsed() > Duration::from_secs(15) {
            let st = svc.status();
            return Err(format!("receiver never got a frame; output status: {st:?}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let connect_s = t0.elapsed().as_secs_f64();
    std::thread::sleep(Duration::from_millis(500));
    let mut sent: Vec<(u64, Instant)> = Vec::new();
    let total = opts.warmup + opts.changes;
    for i in 0..total {
        let rev = 2 + i as u64;
        let at = Instant::now();
        svc.submit(verse_state(rev));
        if i >= opts.warmup {
            sent.push((rev, at));
        }
        let wait = opts.interval.unwrap_or_else(|| Duration::from_millis(250 + (rev * 7919 % 450)));
        std::thread::sleep(wait);
    }
    let clear_rev = 2 + total as u64;
    svc.submit(Arc::new(ProgramState {
        live: Live { rev: PresentRev(clear_rev), content: LiveContent::Cleared(ClearMode::Black), by_operator: true },
        on_air: true,
        black: false,
        desk: rhema_core::Desk::Bible, other: None,
    }));
    std::thread::sleep(Duration::from_millis(1000));
    let render_us_last = svc.compositor().last_render_us;
    let arrivals = rx.stop();
    svc.shutdown();

    let mut first: HashMap<u64, &Arrival> = HashMap::new();
    for a in &arrivals {
        first.entry(a.present).or_insert(a);
    }
    let latencies_ms: Vec<f64> = sent.iter().filter_map(|(rev, at)| first.get(rev).map(|a| (a.at - *at).as_secs_f64() * 1e3)).collect();
    let stamp_mismatches = arrivals.iter().filter(|a| a.stamp != Some(a.revision as u16)).count();
    let bad_rate_frames = arrivals.iter().filter(|a| a.rate != (opts.rate.fps() as i32, 1)).count();
    let clear_at = arrivals.iter().position(|a| a.present == clear_rev);
    let final_is_clear = arrivals.last().is_some_and(|a| a.present == clear_rev);
    let stale_after_clear = clear_at.map_or(0, |i| arrivals.iter().skip(i).filter(|a| a.present != clear_rev).count());
    Ok(Report {
        fps: opts.rate.fps(),
        measured: sent.len(),
        received: latencies_ms.len(),
        latencies_ms,
        connect_s,
        stamp_mismatches,
        bad_rate_frames,
        final_is_clear,
        stale_after_clear,
        render_us_last,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean() -> Report {
        Report { fps: 30, measured: 40, received: 40, latencies_ms: vec![20.0; 40], connect_s: 1.0, stamp_mismatches: 0, bad_rate_frames: 0, final_is_clear: true, stale_after_clear: 0, render_us_last: 0 }
    }

    #[test]
    fn a_run_passes_only_when_every_check_is_clean() {
        assert!(clean().passed());
        // A picture that does not match its metadata is a wrong frame on air: the probe tool
        // used to exit 0 on it.
        assert!(!Report { stamp_mismatches: 1, ..clean() }.passed());
        assert!(!Report { received: 39, ..clean() }.passed());
        assert!(!Report { bad_rate_frames: 1, ..clean() }.passed());
        assert!(!Report { final_is_clear: false, ..clean() }.passed());
        assert!(!Report { stale_after_clear: 1, ..clean() }.passed());
        assert!(!Report { measured: 0, received: 0, ..clean() }.passed(), "nothing measured is not a pass");
    }
}
