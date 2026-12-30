//! Spike S2: operator change → background Rune render → paced NDI sender (60 fps) → NDI receiver.
//! Measures end-to-end latency by stamping a 16-bit sequence number as big blocks in the frame.
//! `cargo run --release -- [path/to/libndi.dylib] [fps]`

mod ndi;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use ndi::*;
use rune::tok::TextStyle;
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig};
use rune::{App, AppSpec, Color, Cx, El, col, el, row, text};

const W: usize = 1920;
const H: usize = 1080;
const BITS: usize = 16;
const BLOCK: usize = 40;
const NAME: &str = "Rhema S2 Spike";

#[derive(Default)]
struct Output { seq: u32 }

fn output_view(s: &Output, _: &mut Cx<Output>) -> El {
    // Sequence stamp: 16 black/white blocks along the top-left, big enough to survive NDI compression.
    let mut stamp = row();
    for b in 0..BITS {
        let on = (s.seq >> b) & 1 == 1;
        stamp = stamp.child(el().size(BLOCK as f32, BLOCK as f32).fill(if on { Color::WHITE } else { Color::BLACK }));
    }
    let card = col().gap(18.0).padding(48.0).radius(16.0).fill(Color::srgba(0x0a0810c8))
        .child(text(format!("Verse change #{}", s.seq)).font(TextStyle::new(30.0, 500.0)).color(Color::srgb(0xc8d2ff)))
        .child(text("For God so loved the world that He gave His only begotten Son, that whoever believes in Him should not perish but have everlasting life.")
            .font(TextStyle::new(56.0, 400.0)).wrap().color(Color::WHITE));
    col().w_full().h_full().child(stamp).child(el().grow(1.0)).child(col().padding(96.0).child(card))
}

struct Slot { frame: Mutex<Option<Arc<Vec<u8>>>>, rendered: AtomicU64 }

fn decode(buf: &[u8], stride: usize) -> u32 {
    let mut v = 0u32;
    for b in 0..BITS {
        let (x, y) = (b * BLOCK + BLOCK / 2, BLOCK / 2);
        let i = y * stride + x * 4;
        let luma = (buf[i] as u32 + buf[i + 1] as u32 + buf[i + 2] as u32) / 3;
        if luma > 128 { v |= 1 << b; }
    }
    v
}

fn pct(v: &mut Vec<f64>, q: f64) -> f64 { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[((v.len() - 1) as f64 * q).round() as usize] }

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let lib = args.get(1).cloned().unwrap_or_else(|| "../../sdk/ndi/macos/libndi.dylib".into());
    let fps: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(60.0);
    let ndi = Arc::new(Ndi::load(&lib).expect("load NDI runtime"));
    let slot = Arc::new(Slot { frame: Mutex::new(None), rendered: AtomicU64::new(0) });
    let stop = Arc::new(AtomicBool::new(false));
    let t_start = Instant::now();
    let now_us = move || t_start.elapsed().as_micros() as u64;

    // Compositor thread: receives "present seq" commands, renders, publishes to the latest-frame slot.
    let (tx, rx) = mpsc::channel::<u32>();
    let render_ms = Arc::new(Mutex::new(Vec::new()));
    {
        let (slot, render_ms) = (slot.clone(), render_ms.clone());
        std::thread::Builder::new().name("compositor".into()).spawn(move || {
            let app = App::new(AppSpec::new("out", (W as f32, H as f32), Output::default, output_view));
            let mut st = HeadlessStepper::new(app, HeadlessStepperConfig::default().size(W as f32, H as f32).scale(1.0).transparent(true)).unwrap();
            let (f, _) = st.step_and_read_rgba().unwrap();
            *slot.frame.lock().unwrap() = Some(Arc::new(f.bytes));
            for seq in rx {
                let t = Instant::now();
                st.update(move |s, _| s.seq = seq);
                let (f, _) = st.step_and_read_rgba().unwrap();
                *slot.frame.lock().unwrap() = Some(Arc::new(f.bytes));
                slot.rendered.store(seq as u64, Release);
                render_ms.lock().unwrap().push(t.elapsed().as_secs_f64() * 1e3);
            }
        }).unwrap();
    }

    // Sender thread: paced to absolute deadlines; sends whatever frame is latest. Never bursts.
    let intervals = Arc::new(Mutex::new(Vec::new()));
    {
        let (ndi, slot, stop, intervals) = (ndi.clone(), slot.clone(), stop.clone(), intervals.clone());
        std::thread::Builder::new().name("ndi-send".into()).spawn(move || unsafe {
            let name = cstr(NAME);
            let send = (ndi.send_create)(&SendCreate { name: name.as_ptr(), groups: std::ptr::null(), clock_video: false, clock_audio: false });
            assert!(!send.is_null(), "send_create failed");
            let period = Duration::from_secs_f64(1.0 / fps);
            let mut next = Instant::now();
            let mut last = None::<Instant>;
            while !stop.load(Relaxed) {
                next += period;
                let now = Instant::now();
                if next > now {
                    let left = next - now;
                    if left > Duration::from_millis(2) { std::thread::sleep(left - Duration::from_millis(2)); }
                    while Instant::now() < next { std::hint::spin_loop(); }
                } else { next = now; } // fell behind: drop the missed slots, don't catch up
                let t = Instant::now();
                if let Some(l) = last { intervals.lock().unwrap().push((t - l).as_secs_f64() * 1e3); }
                last = Some(t);
                let frame = slot.frame.lock().unwrap().clone();
                if let Some(buf) = frame {
                    let vf = VideoFrame { xres: W as i32, yres: H as i32, fourcc: RGBA, fr_n: (fps * 1000.0) as i32, fr_d: 1000, aspect: 16.0 / 9.0,
                        format: PROGRESSIVE, timecode: TC_SYNTH, data: buf.as_ptr() as *mut u8, stride: (W * 4) as i32, metadata: std::ptr::null(), timestamp: 0 };
                    (ndi.send_video)(send, &vf); // synchronous: buffer stays alive across the call
                }
            }
            (ndi.send_destroy)(send);
        }).unwrap();
    }

    // Receiver thread (stand-in for vMix): find our source, decode the stamp, log first arrival per seq.
    let arrivals = Arc::new(Mutex::new(std::collections::HashMap::<u32, u64>::new()));
    let connected = Arc::new(AtomicBool::new(false));
    {
        let (ndi, stop, arrivals, connected) = (ndi.clone(), stop.clone(), arrivals.clone(), connected.clone());
        std::thread::Builder::new().name("ndi-recv".into()).spawn(move || unsafe {
            let find = (ndi.find_create)(&FindCreate { show_local: true, groups: std::ptr::null(), extra_ips: std::ptr::null() });
            let src = loop {
                (ndi.find_wait)(find, 1000);
                let mut n = 0u32;
                let list = (ndi.find_sources)(find, &mut n);
                let found = (0..n as usize).map(|i| *list.add(i)).find(|s| std::ffi::CStr::from_ptr(s.name).to_string_lossy().contains(NAME));
                if let Some(s) = found { break s; }
                if stop.load(Relaxed) { return; }
            };
            let rname = cstr("Rhema S2 Receiver");
            let recv = (ndi.recv_create)(&RecvCreate { source: src, color_format: RECV_RGBX_RGBA, bandwidth: BW_HIGHEST, allow_fields: false, name: rname.as_ptr() });
            (ndi.find_destroy)(find);
            while !stop.load(Relaxed) {
                let mut vf: VideoFrame = std::mem::zeroed();
                if (ndi.recv_capture)(recv, &mut vf, std::ptr::null_mut(), std::ptr::null_mut(), 100) == FRAME_VIDEO {
                    let t = now_us();
                    connected.store(true, Relaxed);
                    let buf = std::slice::from_raw_parts(vf.data, (vf.stride * vf.yres) as usize);
                    let seq = decode(buf, vf.stride as usize);
                    arrivals.lock().unwrap().entry(seq).or_insert(t);
                    (ndi.recv_free_video)(recv, &vf);
                }
            }
            (ndi.recv_destroy)(recv);
        }).unwrap();
    }

    print!("waiting for NDI receiver to connect…");
    while !connected.load(Relaxed) { std::thread::sleep(Duration::from_millis(50)); }
    println!(" connected after {:.1}s", t_start.elapsed().as_secs_f64());
    std::thread::sleep(Duration::from_secs(1));

    // Operator: 80 verse changes at irregular intervals (250–700 ms).
    let mut sent = Vec::new();
    for i in 1..=80u32 {
        sent.push((i, now_us()));
        tx.send(i).unwrap();
        std::thread::sleep(Duration::from_millis(250 + (i as u64 * 7919 % 450)));
    }
    std::thread::sleep(Duration::from_millis(800));
    stop.store(true, Relaxed);
    std::thread::sleep(Duration::from_millis(300));

    let arr = arrivals.lock().unwrap();
    let mut lat: Vec<f64> = sent.iter().filter_map(|(s, t0)| arr.get(s).map(|t1| (*t1 as f64 - *t0 as f64) / 1e3)).collect();
    let missing = sent.len() - lat.len();
    let mut rms = render_ms.lock().unwrap().clone();
    let mut iv = intervals.lock().unwrap().clone();
    let mean = iv.iter().sum::<f64>() / iv.len() as f64;
    let sd = (iv.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / iv.len() as f64).sqrt();
    println!("fps={fps} changes={} received={} missing={missing}", sent.len(), lat.len());
    println!("change → NDI receiver   p50={:6.1}ms p95={:6.1}ms p99={:6.1}ms max={:6.1}ms", pct(&mut lat, 0.5), pct(&mut lat, 0.95), pct(&mut lat, 0.99), pct(&mut lat, 1.0));
    println!("render+readback         p50={:6.2}ms p95={:6.2}ms max={:6.2}ms", pct(&mut rms, 0.5), pct(&mut rms, 0.95), pct(&mut rms, 1.0));
    println!("send interval           mean={mean:6.3}ms sd={sd:5.3}ms p99={:6.3}ms max={:6.3}ms (target {:.3})", pct(&mut iv, 0.99), pct(&mut iv, 1.0), 1e3 / fps);
}
