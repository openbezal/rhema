//! What a fade costs, against a cut. Not a pass or fail test; about a minute:
//! `nice -n 10 cargo test --release -p rhema-output --test fade_cost -- --ignored --nocapture`

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{black, cleared, john};
use rhema_core::{ClearMode, OutputId, ProgramState};
use rhema_output::{AlphaMode, OutputConfig, OutputService, ServiceOptions, ThemeAssets};
use rhema_program::theme::{Background, ImageFit};
use rhema_program::{Rgba, Theme, Transition};

const A: OutputId = OutputId(1);
const LENGTH: u32 = 500;

/// Processor seconds used so far.
fn processor() -> f64 {
    let out = Command::new("ps").args(["-o", "time=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().split(':').fold(0.0, |t, p| t * 60.0 + p.parse::<f64>().unwrap())
}

/// Percent of one core while `f` runs.
fn load(f: impl FnOnce()) -> f64 {
    let (cpu, t) = (processor(), Instant::now());
    f();
    (processor() - cpu) / t.elapsed().as_secs_f64() * 100.0
}

fn spread(mut ms: Vec<f64>) -> String {
    ms.sort_by(f64::total_cmp);
    format!("{:.1}/{:.1}/{:.1}", ms[ms.len() / 2], ms[ms.len() * 95 / 100], ms[ms.len() - 1])
}

#[test]
#[ignore = "a measurement"]
fn cost_against_a_cut() {
    let video = Background::Video { asset: "clip".into(), fit: ImageFit::Cover, brightness: 0.7, tint: None, fallback: Rgba::BLACK, source: None };
    let full = Theme::classic_dark();
    let cases = [
        ("full screen", full.clone(), AlphaMode::None),
        ("lower thirds, see-through", Theme::lower_thirds(), AlphaMode::Straight),
        ("full screen over a video", Theme { background: video, ..full }, AlphaMode::None),
    ];
    let clip = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bar.mp4");
    println!("1920x1080 at 60 a second. Median/95th/worst in ms from the press to the first picture; processor in % of one core");
    for (name, base, alpha) in cases {
        for (how, transition) in [("cut", Transition::Cut), ("fade", Transition::Fade { ms: LENGTH })] {
            let svc = OutputService::start(ServiceOptions::default()).unwrap();
            let theme = Theme { id: "t".into(), builtin: false, transition, ..base.clone() };
            svc.change_themes([theme], ThemeAssets { videos: vec![("clip".into(), clip.clone())], images: vec![] }, None);
            svc.configure(A, OutputConfig { theme: "t".into(), ..OutputConfig::tap(1920, 1080, alpha) }).unwrap();
            let mut rev = 1;
            svc.submit(john(rev));
            std::thread::sleep(Duration::from_millis(1500));
            let before = load(|| std::thread::sleep(Duration::from_secs(2)));
            let mut took: [Vec<f64>; 3] = Default::default();
            let mut press = |state: Arc<ProgramState>, i: usize| {
                let (t, want) = (Instant::now(), state.live.rev);
                svc.submit(state);
                let f = loop {
                    match svc.latest_frame(A).filter(|f| f.present_rev == want) {
                        Some(f) => break f,
                        None => std::thread::sleep(Duration::from_micros(200)),
                    }
                };
                took[i].push((f.ready_at - t).as_secs_f64() * 1000.0);
            };
            // Each press comes in the middle of the fade before it.
            for _ in 0..20 {
                for i in 0..3 {
                    rev += 1;
                    let state = match i {
                        0 => john(rev),
                        1 => cleared(rev, ClearMode::Background),
                        _ => black(&john(rev)),
                    };
                    press(state, i);
                    std::thread::sleep(Duration::from_millis(47));
                }
            }
            let renders = svc.compositor().renders;
            let during = load(|| {
                for _ in 0..8 {
                    rev += 1;
                    svc.submit(john(rev));
                    std::thread::sleep(Duration::from_millis(LENGTH.into()));
                }
            });
            let pictures = svc.compositor().renders - renders;
            std::thread::sleep(Duration::from_millis(500));
            let renders = svc.compositor().renders;
            let after = load(|| std::thread::sleep(Duration::from_secs(2)));
            let left = svc.compositor().renders - renders;
            let [verse, clear, dark] = took.map(spread);
            println!("{name}, {how}: verse {verse}, clear {clear}, black {dark}; processor before {before:.0}%, changing all the time {during:.0}% ({pictures} pictures), after {after:.0}% ({left} pictures)");
            assert_eq!(svc.health().problem, None);
            svc.shutdown();
        }
    }
}
