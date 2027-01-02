//! What outputs cost while nobody receives them. Not a pass or fail test; about a minute:
//! `RHEMA_NDI_RUNTIME=libndi.dylib cargo test --release -p rhema-output --test idle_cost -- --ignored --nocapture`
//! With `RHEMA_OMT_RUNTIME=libomt.dylib` as well, the same again over OMT. Memory is read on macOS only.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{cleared, john};
use rhema_core::{ClearMode, OutputId};
use rhema_output::{AlphaMode, FrameRate, LoadOptions, OutputConfig, OutputKind, OutputService, ServiceOptions, ThemeAssets, Videos, omt_out};
use rhema_program::theme::{self, Background, ImageFit};
use rhema_program::{Rgba, Theme, Transition};

const FEEDS: u32 = 3;
const SIZE: (u32, u32) = (1920, 1080);

fn run(program: &str, args: &[&str]) -> String {
    let id = std::process::id().to_string();
    Command::new(program).args(args).arg(id).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Processor seconds used so far.
fn processor() -> f64 {
    run("ps", &["-o", "time=", "-p"]).trim().split(':').fold(0.0, |t, p| t * 60.0 + p.parse::<f64>().unwrap())
}

/// Percent of one core over `secs`, and pictures sent and drawn a second.
fn load(svc: &OutputService, videos: &Videos, secs: u64, mut each: impl FnMut()) -> String {
    let sent = || svc.status().iter().filter(|s| s.id.0 <= FEEDS).map(|s| s.stats.sent + s.stats.repeated).sum::<u64>();
    let (cpu, before, drawn, decoded, t) = (processor(), sent(), svc.compositor().renders, videos.decoded(), Instant::now());
    while t.elapsed() < Duration::from_secs(secs) {
        each();
        std::thread::sleep(Duration::from_millis(500));
    }
    let s = t.elapsed().as_secs_f64();
    let rate = |n: u64| n as f64 / s;
    format!(
        "processor {:.1}% of a core, {:.1} sent/s, {:.1} drawn/s, {:.1} decoded/s",
        (processor() - cpu) / s * 100.0,
        rate(sent() - before),
        rate(svc.compositor().renders - drawn),
        rate(videos.decoded() - decoded)
    )
}

/// Full-size pictures held, and what the system says this process uses.
fn memory() -> String {
    let regions = run("vmmap", &[]);
    let whole = regions.lines().filter(|l| l.starts_with("MALLOC_LARGE ") && !l.contains("empty") && l.contains("[ 8112K"));
    let summary = run("vmmap", &["-summary"]);
    let rows = summary.lines().filter(|l| ["Physical footprint:", "MALLOC_LARGE", "IOAccelerator", "IOSurface", "owned unmapped"].iter().any(|p| l.starts_with(p)));
    format!("{} full-size pictures\n    {}", whole.count(), rows.collect::<Vec<_>>().join("\n    "))
}

fn measure(what: &str, feed: impl Fn(&str) -> OutputKind) {
    let videos = Videos::default();
    let svc = OutputService::start(ServiceOptions { videos: videos.clone(), ..ServiceOptions::default() }).unwrap();
    let video = Background::Video { asset: "clip".into(), fit: ImageFit::Cover, brightness: 0.7, tint: None, fallback: Rgba::BLACK, source: None };
    let clip = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bar.mp4");
    let moving = Theme { id: "video".into(), builtin: false, background: video, transition: Transition::Fade { ms: 300 }, ..Theme::classic_dark() };
    svc.change_themes([moving], ThemeAssets { videos: vec![("clip".into(), clip)], images: vec![] }, None);
    // As the app has them: each feed, and the desk's own copy of its picture.
    let looks = [(theme::CLASSIC_DARK, AlphaMode::None), (theme::LOWER_THIRDS, AlphaMode::Straight), (theme::MODERN_LIGHT, AlphaMode::None)];
    let screens: Vec<rune::Pixels> = looks.iter().map(|_| rune::Pixels::default()).collect();
    for (i, ((theme, alpha), px)) in (1..).zip(looks.iter().zip(&screens)) {
        let tap = || OutputConfig { theme: (*theme).into(), ..OutputConfig::tap(SIZE.0, SIZE.1, *alpha) };
        svc.configure(OutputId(i), OutputConfig { kind: feed(&format!("Rhema cost {i}")), ..tap() }).unwrap();
        svc.configure(OutputId(100 + i), OutputConfig { kind: OutputKind::Monitor(px.clone()), ..tap() }).unwrap();
    }
    svc.submit(john(1));
    std::thread::sleep(Duration::from_secs(4));
    println!("{what}, {FEEDS} feeds of {}x{}, nobody receiving", SIZE.0, SIZE.1);
    println!("  one verse: {}; last send {:?} us", load(&svc, &videos, 15, || ()), svc.status().iter().take(3).map(|s| s.stats.last_send_us).collect::<Vec<_>>());
    println!("  memory: {}", memory());
    let mut rev = 1;
    let changing = load(&svc, &videos, 10, || {
        rev += 1;
        svc.submit(john(rev));
    });
    println!("  a new verse twice a second: {changing}");
    std::thread::sleep(Duration::from_secs(2));
    println!("  memory after: {}", memory());
    svc.restyle(OutputId(1), "video", Default::default(), Default::default()).unwrap();
    svc.restyle(OutputId(101), "video", Default::default(), Default::default()).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    println!("  a video behind one: {}", load(&svc, &videos, 10, || ()));
    println!("  memory: {}", memory());
    svc.set_watched(false);
    std::thread::sleep(Duration::from_secs(1));
    println!("  and the desk hidden: {}", load(&svc, &videos, 10, || ()));
    svc.set_watched(true);
    svc.submit(cleared(rev + 1, ClearMode::Black));
    std::thread::sleep(Duration::from_secs(2));
    println!("  black, memory: {}", memory());
    assert_eq!(svc.health().problem, None);
    svc.shutdown();
}

/// From the press to the last of three different pictures, in ms.
fn drawing() {
    let svc = OutputService::start(ServiceOptions { cuts_only: true, ..ServiceOptions::default() }).unwrap();
    for (i, theme) in (1..).zip([theme::CLASSIC_DARK, theme::LOWER_THIRDS, theme::MODERN_LIGHT]) {
        svc.configure(OutputId(i), OutputConfig { theme: theme.into(), ..OutputConfig::tap(SIZE.0, SIZE.1, AlphaMode::None) }).unwrap();
    }
    let mut ms: Vec<f64> = (1..=100)
        .map(|rev| {
            std::thread::sleep(Duration::from_millis(50));
            let t = Instant::now();
            svc.submit(john(rev));
            assert!(svc.wait_idle(Duration::from_secs(20)));
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    println!("a verse on three outputs: first {:.1} ms", ms.remove(0));
    ms.sort_by(f64::total_cmp);
    println!("  then median {:.1}, 95th {:.1}, worst {:.1} ms", ms[49], ms[94], ms[98]);
    svc.shutdown();
}

#[test]
#[ignore = "a measurement"]
fn cost_with_nobody_receiving() {
    drawing();
    if let Some(lib) = std::env::var_os("RHEMA_NDI_RUNTIME").map(PathBuf::from) {
        rhema_ndi::loader::load(&LoadOptions { explicit: Some(lib), ..Default::default() }).unwrap();
        measure("NDI", |name| OutputKind::Ndi { source_name: name.into(), rate: FrameRate::Fps30 });
    }
    if let Some(lib) = std::env::var_os("RHEMA_OMT_RUNTIME").map(PathBuf::from) {
        let runtime = omt_out::LoadOptions { explicit: Some(lib), ..Default::default() };
        measure("OMT", |name| omt_out::transport(name, FrameRate::Fps30, runtime.clone()));
    }
}
