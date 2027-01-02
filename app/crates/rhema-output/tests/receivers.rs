//! What an output does while nobody receives it, and once somebody does.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::{john, wait_for};
use rhema_output::{AlphaMode, Frame, FrameRate, OutputConfig, OutputId, OutputKind, OutputService, ServiceOptions, ThemeAssets, VideoOut, Videos};
use rhema_program::theme::{Background, ImageFit};
use rhema_program::{Rgba, Theme};

/// A feed with as many receivers as the test says.
struct Feed(Arc<AtomicU32>);
impl VideoOut for Feed {
    fn send(&mut self, _: &Frame) -> Result<(), String> {
        Ok(())
    }
    fn connections(&mut self) -> Option<u32> {
        Some(self.0.load(Relaxed))
    }
}

/// With nobody receiving, only the operator's monitor needs the video. It is at full speed again
/// for the first receiver, also when the desk is hidden and it had stood still.
#[test]
fn a_video_moves_at_full_speed_only_while_somebody_receives_it() {
    let videos = Videos::default();
    let svc = OutputService::start(ServiceOptions { videos: videos.clone(), ..ServiceOptions::default() }).unwrap();
    let background = Background::Video { asset: "clip".into(), fit: ImageFit::Stretch, brightness: 1.0, tint: None, fallback: Rgba::BLACK, source: None };
    let theme = Theme { id: "clip".into(), builtin: false, background, ..Theme::classic_dark() };
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bar.mp4");
    svc.change_themes([theme], ThemeAssets { videos: vec![("clip".into(), file)], images: vec![] }, None);
    let look = || OutputConfig { theme: "clip".into(), ..OutputConfig::tap(640, 360, AlphaMode::None) };
    let here = Arc::new(AtomicU32::new(0));
    let h = here.clone();
    let kind = OutputKind::Paced { name: "feed".into(), rate: FrameRate::Fps30, factory: Arc::new(move || Ok(Box::new(Feed(h.clone())) as Box<dyn VideoOut>)) };
    svc.configure(OutputId(1), OutputConfig { kind, ..look() }).unwrap();
    svc.configure(OutputId(2), OutputConfig { kind: OutputKind::Monitor(rune::Pixels::default()), ..look() }).unwrap();
    svc.submit(john(1));
    wait_for(Duration::from_secs(60), || (videos.decoded() > 3 && svc.status().iter().any(|s| s.id == OutputId(2) && s.stats.sent > 1)).then_some(()));
    let rate = |settle: u64| {
        std::thread::sleep(Duration::from_millis(settle));
        let (n, t) = (videos.decoded(), Instant::now());
        std::thread::sleep(Duration::from_secs(1));
        (videos.decoded() - n) as f64 / t.elapsed().as_secs_f64()
    };
    let monitored = rate(1500);
    assert!((3.0..=11.5).contains(&monitored), "{monitored} a second for the monitor");
    svc.set_watched(false);
    assert_eq!(rate(500), 0.0, "nobody sees it");
    here.store(1, Relaxed);
    let received = rate(500);
    // Relative: a busy computer may not manage all 30.
    assert!(received > monitored * 1.4, "{received} a second for a receiver, {monitored} for the monitor");
    here.store(0, Relaxed);
    assert_eq!(rate(1500), 0.0, "and still again once it has gone");
    svc.shutdown();
}
