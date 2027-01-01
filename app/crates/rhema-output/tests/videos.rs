//! Videos behind the words, through the public API with real decoding and real drawing: they go
//! on by themselves, and never hold the words up.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::{black, cleared, john, wait_for, words};
use rhema_core::{ClearMode, PresentRev};
use rhema_output::video::{Decoder, Picture, VideoProblem};
use rhema_output::{AlphaMode, Frame, KeyedBlack, OutputConfig, OutputId, OutputKind, OutputService, ServiceOptions, ThemeAssets, Videos};
use rhema_program::theme::{Background, ImageFit};
use rhema_program::{Rgba, Theme};

const FALLBACK: Rgba = Rgba::rgb(0x187020);
const A: OutputId = OutputId(1);
const B: OutputId = OutputId(2);
const LONG: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn theme(id: &str, asset: &str) -> Theme {
    let background = Background::Video { asset: asset.into(), fit: ImageFit::Stretch, brightness: 1.0, tint: None, fallback: FALLBACK, source: None };
    Theme { id: id.into(), name: format!("Theme {id}"), builtin: false, background, ..Theme::classic_dark() }
}

fn start(videos: &Videos, files: &[(&str, PathBuf)]) -> OutputService {
    let svc = OutputService::start(ServiceOptions { videos: videos.clone(), ..ServiceOptions::default() }).unwrap();
    let videos = files.iter().map(|(a, p)| ((*a).to_owned(), p.clone())).collect();
    svc.change_themes(files.iter().map(|(a, _)| theme(a, a)), ThemeAssets { videos, ..ThemeAssets::default() }, None);
    svc
}

fn tap(theme: &str, (w, h): (u32, u32), alpha: AlphaMode) -> OutputConfig {
    OutputConfig { theme: theme.into(), ..OutputConfig::tap(w, h, alpha) }
}
const SMALL: (u32, u32) = (640, 360);

/// How far the bar in the test files has grown, 0 to 1, read above the words.
fn bar(f: &Frame) -> f32 {
    let row = &f.pixels[f.width as usize * 4 * 3..][..f.width as usize * 4];
    row.as_chunks::<4>().0.iter().filter(|q| q[0] > 128).count() as f32 / f.width as f32
}

fn next(svc: &OutputService, id: OutputId) -> Arc<Frame> {
    wait_for(Duration::from_secs(60), || svc.latest_frame(id))
}
fn frame_for(svc: &OutputService, id: OutputId, rev: u64) -> Arc<Frame> {
    wait_for(Duration::from_secs(60), || svc.latest_frame(id).filter(|f| f.present_rev == PresentRev(rev)))
}
fn is_flat(f: &Frame, c: Rgba) -> bool {
    f.pixels.as_chunks::<4>().0.iter().all(|p| *p == c.0)
}
/// Whether the row above the words is `c`.
fn is_behind(f: &Frame, c: Rgba) -> bool {
    f.pixels[f.width as usize * 12..][..f.width as usize * 4].as_chunks::<4>().0.iter().all(|p| p.iter().zip(c.0).all(|(a, b)| a.abs_diff(b) < 3))
}
/// Wait until the video itself is on `id`.
fn playing(svc: &OutputService, id: OutputId) -> f32 {
    wait_for(Duration::from_secs(60), || svc.latest_frame(id).map(|f| bar(&f)).filter(|b| *b > 0.0))
}

#[test]
fn a_video_plays_on_through_verses_parts_and_clear() {
    let svc = start(&Videos::default(), &[("clip", fixture("bar.mp4"))]);
    svc.configure(A, tap("clip", SMALL, AlphaMode::None)).unwrap();
    svc.submit(words(1, LONG));
    let from = playing(&svc, A);
    let begun = Instant::now();
    let mut last = from;
    let mut rev = 1;
    // Every 40 ms something changes: a verse, a part, Clear with the background.
    for i in 0..120u64 {
        match i % 4 {
            0 => {
                rev += 1;
                svc.submit(words(rev, LONG));
            }
            1 => svc.set_page(PresentRev(rev), 1),
            2 => {
                rev += 1;
                svc.submit(cleared(rev, ClearMode::Background));
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(40));
        let Some(f) = svc.latest_frame(A) else { continue };
        let now = bar(&f);
        // 2 seconds a round. Only the round's end goes back.
        let moved = (now - last).rem_euclid(0.94);
        assert!(moved < 0.25, "jumped from {last} to {now} at step {i}");
        last = now;
    }
    // After several rounds it is where the clock says, whatever happened above it.
    let want = (from + begun.elapsed().as_secs_f32() / 2.0 * 0.9375) % 0.9375;
    let off = (last - want).rem_euclid(0.9375);
    assert!(off.min(0.9375 - off) < 0.12, "at {last}, the clock says {want}");
    svc.shutdown();
}

#[test]
fn outputs_sharing_a_video_are_in_step_and_it_is_decoded_once() {
    let videos = Videos::default();
    let svc = start(&videos, &[("clip", fixture("bar.mp4"))]);
    svc.configure(A, tap("clip", SMALL, AlphaMode::None)).unwrap();
    svc.configure(B, tap("clip", (320, 180), AlphaMode::None)).unwrap();
    svc.submit(john(1));
    playing(&svc, A);
    assert_eq!(videos.open_files(), 1);
    let (count, t) = (videos.decoded(), Instant::now());
    let mut worst = 0.0f32;
    for _ in 0..60 {
        let (a, b) = (next(&svc, A), next(&svc, B));
        let apart = (bar(&a) - bar(&b)).abs();
        worst = worst.max(apart.min(0.9375 - apart));
        std::thread::sleep(Duration::from_millis(15));
    }
    // Read a moment apart, so one picture of difference is the reader's.
    assert!(worst < 0.04, "{worst} apart");
    let rate = (videos.decoded() - count) as f64 / t.elapsed().as_secs_f64();
    assert!(rate < 33.0, "{rate} pictures a second");
    svc.shutdown();
}

#[test]
fn it_stands_still_while_nothing_shows_it_and_stops_when_unused() {
    let videos = Videos::default();
    let svc = start(&videos, &[("clip", fixture("bar.gif"))]);
    let quiet = |what: &str| {
        std::thread::sleep(Duration::from_millis(250));
        let before = (videos.decoded(), svc.compositor().renders);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!((videos.decoded(), svc.compositor().renders), before, "{what}");
    };
    quiet("a saved theme no output uses");
    assert_eq!(videos.open_files(), 0);

    svc.configure(A, tap("clip", SMALL, AlphaMode::Straight)).unwrap();
    svc.submit(john(1));
    playing(&svc, A);
    svc.submit(black(&john(2)));
    quiet("Black");
    svc.submit(cleared(3, ClearMode::Transparent));
    quiet("a see-through Clear");
    assert!(is_flat(&next(&svc, A), Rgba::TRANSPARENT));
    assert_eq!(videos.open_files(), 1, "ready to go on");
    svc.submit(john(4));
    let count = videos.decoded();
    wait_for(Duration::from_secs(5), || (videos.decoded() > count + 3).then_some(()));

    svc.restyle(A, rhema_program::theme::CLASSIC_DARK, Default::default(), KeyedBlack::Opaque).unwrap();
    wait_for(Duration::from_secs(5), || (videos.open_files() == 0).then_some(()));
    quiet("another theme");
    svc.shutdown();
}

/// Behaves for a while, then hangs for good.
struct Hangs(u32);
impl Decoder for Hangs {
    fn next(&mut self, _: f64) -> Result<Option<Picture>, String> {
        if self.0 == 0 {
            loop {
                std::thread::park();
            }
        }
        self.0 -= 1;
        Ok(Some(Picture { width: 2, height: 2, rgba: Arc::from([200u8, 0, 0, 255].repeat(4)) }))
    }
    fn wait(&self, at_least: f64) -> f64 {
        at_least
    }
}

/// Milliseconds from asking to the picture, worst of 20, for a verse, Clear and Black.
fn worst(svc: &OutputService) -> [f64; 3] {
    let mut worst = [0f64; 3];
    let mut rev = 100;
    for _ in 0..20 {
        for (i, w) in worst.iter_mut().enumerate() {
            rev += 1;
            let state = match i {
                0 => john(rev),
                1 => cleared(rev, ClearMode::Background),
                _ => black(&john(rev)),
            };
            let t = Instant::now();
            svc.submit(state);
            wait_for(Duration::from_secs(5), || svc.latest_frame(A).filter(|f| f.present_rev == PresentRev(rev)));
            *w = w.max(t.elapsed().as_secs_f64() * 1e3);
        }
    }
    worst
}

#[test]
fn a_decoder_that_hangs_or_fails_never_delays_the_words_clear_or_black() {
    for good in [0, 5] {
        let videos = Videos::with(Arc::new(move |_| Ok(Box::new(Hangs(good)))));
        let svc = start(&videos, &[("clip", "clip".into())]);
        svc.configure(A, tap("clip", SMALL, AlphaMode::None)).unwrap();
        svc.submit(john(1));
        let behind = if good == 0 { FALLBACK } else { Rgba([200, 0, 0, 255]) };
        wait_for(Duration::from_secs(60), || svc.latest_frame(A).filter(|f| is_behind(f, behind)));
        wait_for(Duration::from_secs(5), || (svc.health().video.map(|v| v.1) == Some(VideoProblem::Stuck)).then_some(()));
        let hung = worst(&svc);
        svc.submit(john(500));
        assert!(is_behind(&frame_for(&svc, A, 500), behind), "the last picture stays");
        assert_eq!(svc.health().problem, None);
        svc.restyle(A, rhema_program::theme::CLASSIC_DARK, Default::default(), KeyedBlack::Opaque).unwrap();
        let still = worst(&svc);
        println!("after {good} pictures: hung {hung:.1?} ms, still {still:.1?} ms");
        for (h, s) in hung.iter().zip(still) {
            assert!(*h < s.max(20.0) * 3.0, "hung {hung:?} still {still:?}");
        }
        svc.shutdown();
    }
}

#[test]
fn a_file_that_cannot_play_shows_the_fallback_colour_and_says_why() {
    for (file, why) in [(PathBuf::from("/nowhere/clip.mp4"), VideoProblem::Missing), (Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"), VideoProblem::Unplayable)] {
        let told = Arc::new(AtomicBool::new(false));
        let on = told.clone();
        let options = ServiceOptions { on_change: Some(Arc::new(move || on.store(true, Relaxed))), ..ServiceOptions::default() };
        let svc = OutputService::start(options).unwrap();
        svc.change_themes([theme("clip", "clip")], ThemeAssets { videos: vec![("clip".into(), file)], images: vec![("clip".into(), rune::Pixels::from_rgba(1, 1, vec![255; 4]))] }, None);
        svc.configure(A, tap("clip", SMALL, AlphaMode::None)).unwrap();
        svc.submit(john(1));
        wait_for(Duration::from_secs(60), || (svc.health().video == Some(("Theme clip".into(), why))).then_some(()));
        wait_for(Duration::from_secs(5), || told.load(Relaxed).then_some(()));
        svc.submit(john(2));
        assert!(is_behind(&frame_for(&svc, A, 2), FALLBACK));
        svc.shutdown();
    }
}

#[test]
fn operator_monitors_follow_a_video_at_a_modest_rate_and_the_words_at_once() {
    let videos = Videos::default();
    let svc = start(&videos, &[("clip", fixture("bar.mp4"))]);
    svc.configure(B, OutputConfig { kind: OutputKind::Monitor(rune::Pixels::default()), ..tap("clip", SMALL, AlphaMode::None) }).unwrap();
    svc.submit(john(1));
    let sent = |id: OutputId| svc.status().iter().find(|s| s.id == id).map_or(0, |s| s.stats.sent);
    wait_for(Duration::from_secs(60), || (videos.decoded() > 3 && sent(B) > 1).then_some(()));
    let (d, s, t) = (videos.decoded(), sent(B), Instant::now());
    std::thread::sleep(Duration::from_secs(1));
    let per = |n: u64| n as f64 / t.elapsed().as_secs_f64();
    let (decoded, shown) = (per(videos.decoded() - d), per(sent(B) - s));
    assert!((3.0..=11.5).contains(&decoded) && (3.0..=11.5).contains(&shown), "decoded {decoded}, shown {shown} a second");
    // With a real output beside it, that one gets every picture and the monitor does not.
    svc.configure(A, tap("clip", SMALL, AlphaMode::None)).unwrap();
    frame_for(&svc, A, 1);
    std::thread::sleep(Duration::from_millis(300));
    let (a, b, t) = (sent(A), sent(B), Instant::now());
    std::thread::sleep(Duration::from_secs(1));
    let per = |n: u64| n as f64 / t.elapsed().as_secs_f64();
    let (full, modest) = (per(sent(A) - a), per(sent(B) - b));
    // Relative: a busy computer may not manage all 30.
    assert!(full > modest * 1.4 && modest < 13.0, "output {full}, monitor {modest} a second");
    svc.shutdown();
}
