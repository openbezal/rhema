//! What a video behind the words costs, against a still background. Not a pass or fail test:
//! `RHEMA_VIDEO=clip.mp4 cargo test --release -p rhema-output --test video_cost -- --ignored --nocapture`

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use common::{cleared, john};
use rhema_core::{ClearMode, PresentRev};
use rhema_output::{AlphaMode, OutputConfig, OutputId, OutputService, ServiceOptions, ThemeAssets, Videos};
use rhema_program::theme::{Background, ImageFit};
use rhema_program::{Rgba, Theme};

/// Processor seconds used so far, and resident memory in MB.
fn usage() -> (f64, f64) {
    let out = Command::new("ps").args(["-o", "time=,rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut it = out.split_whitespace();
    let time = it.next().unwrap().split(':').fold(0.0, |t, p| t * 60.0 + p.parse::<f64>().unwrap());
    (time, it.next().unwrap().parse::<f64>().unwrap() / 1024.0)
}

fn load() -> String {
    let out = Command::new("uptime").output().unwrap();
    String::from_utf8_lossy(&out.stdout).rsplit("averages:").next().unwrap_or_default().trim().to_owned()
}

fn spread(mut ms: Vec<f64>) -> String {
    ms.sort_by(f64::total_cmp);
    format!("{:.1}/{:.1}/{:.1}", ms[ms.len() / 2], ms[ms.len() * 95 / 100], ms[ms.len() - 1])
}

fn theme(id: &str, background: Background) -> Theme {
    Theme { id: id.into(), name: id.into(), builtin: false, background, ..Theme::classic_dark() }
}

#[test]
#[ignore = "a measurement"]
fn cost_against_a_still_background() {
    let file = PathBuf::from(std::env::var("RHEMA_VIDEO").expect("RHEMA_VIDEO names a video"));
    let videos = Videos::default();
    let svc = OutputService::start(ServiceOptions { videos: videos.clone(), ..ServiceOptions::default() }).unwrap();
    let video = Background::Video { asset: "clip".into(), fit: ImageFit::Cover, brightness: 0.7, tint: None, fallback: Rgba::BLACK, source: None };
    let still = Background::Solid { color: Rgba::rgb(0x203040) };
    svc.change_themes([theme("video", video), theme("still", still)], ThemeAssets { videos: vec![("clip".into(), file)], images: vec![] }, None);
    let mut rev = 1;
    println!("median/95th/worst in ms from the press to the finished frame");
    for (name, outputs) in [("still", 1), ("video", 1), ("still", 2), ("video", 2), ("still", 1)] {
        for i in 1..=2 {
            let _ = svc.stop(OutputId(i));
        }
        for i in 1..=outputs {
            svc.configure(OutputId(i), OutputConfig { theme: name.into(), ..OutputConfig::tap(1920, 1080, AlphaMode::None) }).unwrap();
        }
        rev += 1;
        svc.submit(john(rev));
        std::thread::sleep(Duration::from_secs(2));
        let ((cpu, _), count, t) = (usage(), videos.decoded(), Instant::now());
        std::thread::sleep(Duration::from_secs(5));
        let (secs, now) = (t.elapsed().as_secs_f64(), usage());
        let (cpu, rate) = ((now.0 - cpu) / secs * 100.0, (videos.decoded() - count) as f64 / secs);
        let (mut verse, mut clear) = (Vec::new(), Vec::new());
        for i in 0..200 {
            rev += 1;
            let shown = i % 2 == 0;
            let t = Instant::now();
            svc.submit(if shown { john(rev) } else { cleared(rev, ClearMode::Background) });
            for o in 1..=outputs {
                while svc.latest_frame(OutputId(o)).is_none_or(|f| f.present_rev != PresentRev(rev)) {
                    assert!(t.elapsed() < Duration::from_secs(10));
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
            if shown { &mut verse } else { &mut clear }.push(t.elapsed().as_secs_f64() * 1000.0);
            std::thread::sleep(Duration::from_millis(37));
        }
        println!("{name} x{outputs}: cpu {cpu:.0}% of one core, {:.0} MB, {rate:.1} pictures/s, verse {}, clear {}, load {}", now.1, spread(verse), spread(clear), load());
    }
    // Back and forth between themes, then as much again: the second lot must add nothing.
    svc.configure(OutputId(1), OutputConfig { theme: "video".into(), ..OutputConfig::tap(1920, 1080, AlphaMode::None) }).unwrap();
    for lot in 0..4 {
        for i in 0..30 {
            let name = if i % 2 == 0 { "still" } else { "video" };
            svc.configure(OutputId(1), OutputConfig { theme: name.into(), ..OutputConfig::tap(1920, 1080, AlphaMode::None) }).unwrap();
            std::thread::sleep(Duration::from_millis(150));
        }
        println!("after {} theme changes: {:.0} MB, {} open", (lot + 1) * 30, usage().1, videos.open_files());
    }
    svc.shutdown();
}
