//! Spike S3: compositor frame → projector window. The compositor thread renders off-thread and
//! hands the RGBA buffer to a `Pixels` shown by a shared projector window (`set_shared_gpu_only`,
//! one CPU→GPU upload, no UI-state round trip). Measures change → projector present.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rune::tok::TextStyle;
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig};
use rune::{App, AppSpec, Color, Cx, El, FrameGate, FrameStage, Pixels, SharedWindowSpec, StageBoundary, col, el, text};

const W: u32 = 1920;
const H: u32 = 1080;

#[derive(Default)]
struct Output { seq: u32 }
fn output_view(s: &Output, _: &mut Cx<Output>) -> El {
    let card = col().gap(18.0).padding(48.0).radius(16.0).fill(Color::srgba(0x0a0810c8))
        .child(text(format!("Verse change #{}", s.seq)).font(TextStyle::new(30.0, 500.0)).color(Color::srgb(0xc8d2ff)))
        .child(text("For God so loved the world that He gave His only begotten Son, that whoever believes in Him should not perish but have everlasting life.")
            .font(TextStyle::new(56.0, 400.0)).wrap().color(Color::WHITE));
    col().w_full().h_full().fill(Color::srgb(0x121014)).child(el().grow(1.0)).child(col().padding(96.0).child(card))
}

struct Desk { px: Pixels, status: String }
fn desk_view(s: &Desk, _: &mut Cx<Desk>) -> El {
    col().w_full().h_full().center().fill(Color::srgb(0x121014))
        .child(text(&s.status).font(TextStyle::new(16.0, 500.0)).color(Color::WHITE))
}
fn projector_view(s: &Desk, _: &mut Cx<Desk>) -> El {
    el().w_full().h_full().fill(Color::BLACK).pixels(&s.px)
}

static PUBLISHED: AtomicU64 = AtomicU64::new(0);
static UPLOADING: AtomicU64 = AtomicU64::new(0);
static PRESENTED: AtomicU64 = AtomicU64::new(0);

fn pct(v: &mut [f64], q: f64) -> f64 { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[((v.len() - 1) as f64 * q).round() as usize] }

fn main() {
    let px = Pixels::from_shared(W, H, Arc::from(vec![0u8; (W * H * 4) as usize]));
    let t0 = Instant::now();
    let changed_at: Arc<Mutex<HashMap<u64, f64>>> = Arc::default();
    let shown: Arc<Mutex<Vec<f64>>> = Arc::default();
    let render_ms: Arc<Mutex<Vec<f64>>> = Arc::default();

    let mut app = App::new_with(AppSpec::new("S3 operator", (420.0, 120.0), || Desk { px: Pixels::new(), status: String::new() }, desk_view),
        { let px = px.clone(); move || Desk { px, status: "running…".into() } });
    let (ca, sh) = (changed_at.clone(), shown.clone());
    app.shared_window(SharedWindowSpec::new("projector", "Projector", (960.0, 540.0), projector_view)
        .on_frame_stage_when(FrameGate::new(true), move |ev| {
            match (ev.stage(), ev.boundary()) {
                (FrameStage::Upload, StageBoundary::Begin) => UPLOADING.store(PUBLISHED.load(Acquire), Release),
                (FrameStage::Present, StageBoundary::End) => {
                    let seq = UPLOADING.load(Acquire);
                    if seq > PRESENTED.load(Relaxed) {
                        PRESENTED.store(seq, Relaxed);
                        let now = t0.elapsed().as_secs_f64() * 1e3;
                        if let Some(c) = ca.lock().unwrap().get(&seq) { sh.lock().unwrap().push(now - c); }
                    }
                }
                _ => {}
            }
        }));
    let handle = app.handle();

    let (tx, rx) = mpsc::channel::<u64>();
    { let (px, rms) = (px.clone(), render_ms.clone());
      std::thread::Builder::new().name("compositor".into()).spawn(move || {
        let a = App::new(AppSpec::new("out", (W as f32, H as f32), Output::default, output_view));
        let mut st = HeadlessStepper::new(a, HeadlessStepperConfig::default().size(W as f32, H as f32).scale(1.0)).unwrap();
        st.step_and_read_rgba().unwrap();
        for seq in rx {
            let t = Instant::now();
            st.update(move |s, _| s.seq = seq as u32);
            let (f, _) = st.step_and_read_rgba().unwrap();
            px.set_shared_gpu_only(f.width, f.height, Arc::from(f.bytes));
            PUBLISHED.store(seq, Release);
            rms.lock().unwrap().push(t.elapsed().as_secs_f64() * 1e3);
        }
      }).unwrap(); }

    { let (ca, sh, rms) = (changed_at.clone(), shown.clone(), render_ms.clone());
      std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        for i in 1..=60u64 {
            ca.lock().unwrap().insert(i, t0.elapsed().as_secs_f64() * 1e3);
            tx.send(i).unwrap();
            std::thread::sleep(Duration::from_millis(250 + (i * 7919 % 450)));
        }
        std::thread::sleep(Duration::from_millis(500));
        let mut s = sh.lock().unwrap().clone();
        let mut r = rms.lock().unwrap().clone();
        println!("changes=60 shown={} (skipped {})", s.len(), 60 - s.len());
        println!("change → projector present  p50={:5.1}ms p95={:5.1}ms p99={:5.1}ms max={:5.1}ms", pct(&mut s, 0.5), pct(&mut s, 0.95), pct(&mut s, 0.99), pct(&mut s, 1.0));
        println!("render+readback              p50={:5.2}ms p95={:5.2}ms", pct(&mut r, 0.5), pct(&mut r, 0.95));
        handle.update(|d, tx| { d.status = "done".into(); tx.quit(); });
      }); }
    app.run();
}
