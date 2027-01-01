//! Output service tests through the public API with real headless rendering and fake
//! transports (no NDI runtime, no windows).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rhema_core::{ClearMode, Live, LiveContent, LiveVerse, Passage, PassageRef, PresentRev, ProgramState, TranslationCode};
use rhema_output::{AlphaMode, Frame, FrameRate, OutputConfig, OutputId, OutputKind, OutputService, ServiceOptions, SinkState, VideoOut};
use rhema_program::theme;

fn john(rev: u64) -> Arc<ProgramState> {
    let v = PassageRef::new(43, 3, 16).unwrap();
    Arc::new(ProgramState {
        live: Live {
            rev: PresentRev(rev),
            content: LiveContent::Scripture {
                passage: Passage::verse(v),
                book: None,
                primary: TranslationCode::new("KJV").unwrap(),
                secondary: None,
                verses: vec![LiveVerse { verse: v, primary: format!("For God so loved the world ({rev}).").into(), secondary: None }],
            },
            by_operator: true,
        },
        on_air: true,
        black: false,
        desk: rhema_core::Desk::Bible, other: None,
    })
}

fn cleared(rev: u64, mode: ClearMode) -> Arc<ProgramState> {
    Arc::new(ProgramState { live: Live { rev: PresentRev(rev), content: LiveContent::Cleared(mode), by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None })
}

fn wait_for<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + timeout;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn service() -> OutputService {
    OutputService::start(ServiceOptions::default()).unwrap()
}

fn tap(alpha: AlphaMode, theme_id: &str) -> OutputConfig {
    OutputConfig { theme: theme_id.into(), ..OutputConfig::tap(640, 360, alpha) }
}

/// Drain a tap until its newest frame is for `rev`.
fn frame_for(svc: &OutputService, id: OutputId, rev: u64) -> Arc<Frame> {
    let mut last = None;
    wait_for(Duration::from_secs(20), || {
        if let Some(f) = svc.latest_frame(id) {
            last = Some(f);
        }
        last.clone().filter(|f| f.present_rev == PresentRev(rev))
    })
}

#[test]
fn unchanged_state_renders_nothing_and_shared_looks_render_once() {
    let svc = service();
    let main = tap(AlphaMode::None, theme::CLASSIC_DARK);
    svc.configure(OutputId(1), main.clone()).unwrap();
    svc.configure(OutputId(2), tap(AlphaMode::None, theme::CLASSIC_DARK)).unwrap();
    svc.submit(john(1));
    let a = frame_for(&svc, OutputId(1), 1);
    let b = frame_for(&svc, OutputId(2), 1);
    assert!(Arc::ptr_eq(&a, &b), "outputs sharing a Look get the same Arc<Frame>");
    let renders = svc.compositor().renders;
    for _ in 0..5 {
        svc.submit(john(1));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(svc.compositor().renders, renders, "an unchanged state produces zero renders (OUT-01)");
    // A keyed output of the same theme is a different Look: one more render, not two.
    svc.configure(OutputId(3), tap(AlphaMode::Straight, theme::CLASSIC_DARK)).unwrap();
    let c = frame_for(&svc, OutputId(3), 1);
    assert_ne!(c.look, a.look);
    assert_eq!(svc.compositor().renders, renders + 1);
    svc.shutdown();
}

#[test]
fn clear_always_sticks_and_revisions_only_grow() {
    let svc = service();
    svc.configure(OutputId(1), tap(AlphaMode::Straight, theme::LOWER_THIRDS)).unwrap();
    svc.submit(john(1));
    frame_for(&svc, OutputId(1), 1);
    for r in 2..=100 {
        svc.submit(john(r));
    }
    svc.submit(cleared(101, ClearMode::Transparent));
    // (A Clear whose pixels equal the frame already on air is not re-rendered: same picture.)
    let f = frame_for(&svc, OutputId(1), 101);
    assert!(f.pixels.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 0]), "final frame is the transparent Clear");
    let st = &svc.status()[0];
    assert_eq!(st.stats.rejected, 0);
    assert!(svc.compositor().renders < 100, "rapid changes coalesce in the compositor");
    svc.shutdown();
}

#[test]
fn alpha_is_converted_once_per_look() {
    let svc = service();
    svc.configure(OutputId(1), tap(AlphaMode::Straight, theme::LOWER_THIRDS)).unwrap();
    svc.configure(OutputId(2), tap(AlphaMode::Premultiplied, theme::LOWER_THIRDS)).unwrap();
    svc.configure(OutputId(3), tap(AlphaMode::None, theme::LOWER_THIRDS)).unwrap();
    svc.submit(john(1));
    let (s, p, n) = (frame_for(&svc, OutputId(1), 1), frame_for(&svc, OutputId(2), 1), frame_for(&svc, OutputId(3), 1));
    // Find a plate pixel (alpha 0xd9 in straight) and compare the three encodings.
    let i = s.pixels.as_chunks::<4>().0.iter().position(|q| q[3] == 0xd9).expect("plate pixel");
    let (qs, qp, qn) = (&s.pixels[i * 4..i * 4 + 4], &p.pixels[i * 4..i * 4 + 4], &n.pixels[i * 4..i * 4 + 4]);
    let mul = |c: u8| ((c as f64 * 0xd9 as f64) / 255.0).round() as u8;
    assert_eq!(qp, &[mul(qs[0]), mul(qs[1]), mul(qs[2]), 0xd9]);
    assert_eq!(qn, &[mul(qs[0]), mul(qs[1]), mul(qs[2]), 255]);
    assert_eq!(&s.pixels[..4], &[0, 0, 0, 0]);
    assert_eq!(&n.pixels[..4], &[0, 0, 0, 255], "opaque output composites over black");
    svc.shutdown();
}

/// Records every frame it is asked to send.
struct Recorder(Arc<Mutex<Vec<(Instant, u64, u64)>>>);
impl VideoOut for Recorder {
    fn send(&mut self, f: &Frame) -> Result<(), String> {
        self.0.lock().unwrap().push((Instant::now(), f.rev.0, f.present_rev.0));
        Ok(())
    }
}

#[test]
fn paced_output_ends_on_the_last_revision_at_exact_cadence() {
    let svc = service();
    let log: Arc<Mutex<Vec<(Instant, u64, u64)>>> = Arc::default();
    let l2 = log.clone();
    let kind = OutputKind::Paced { name: "rec".into(), rate: FrameRate::Fps60, factory: Arc::new(move || Ok(Box::new(Recorder(l2.clone())) as Box<dyn VideoOut>)) };
    svc.configure(OutputId(1), OutputConfig { kind, ..OutputConfig::tap(640, 360, AlphaMode::Straight) }).unwrap();
    for r in 1..=100 {
        svc.submit(john(r));
    }
    svc.submit(cleared(101, ClearMode::Black));
    wait_for(Duration::from_secs(20), || log.lock().unwrap().last().filter(|e| e.2 == 101).map(|_| ()));
    std::thread::sleep(Duration::from_millis(300));
    let log = log.lock().unwrap().clone();
    assert!(log.windows(2).all(|w| w[1].1 >= w[0].1), "frame revisions never go backwards");
    assert_eq!(log.last().unwrap().2, 101, "the final frame is the Clear");
    // Cadence: after warm-up, intervals are ~16.7 ms and never a burst. A single interval can
    // be short on a busy machine (a send that went out late is followed by one on the original
    // grid, and a wake-up more than a period late by one immediate send), so the burst check
    // counts sends per 100 ms: 6 fit at 60 fps, and a catch-up burst would be many more.
    let times: Vec<Instant> = log.iter().skip(5).map(|e| e.0).collect();
    let most = (0..times.len()).map(|i| times[i..].iter().take_while(|t| **t - times[i] < Duration::from_millis(100)).count()).max().unwrap_or(0);
    assert!(most <= 8, "no catch-up burst: {most} sends within 100 ms");
    let iv: Vec<f64> = log.windows(2).skip(5).map(|w| (w[1].0 - w[0].0).as_secs_f64() * 1e3).collect();
    let mean = iv.iter().sum::<f64>() / iv.len() as f64;
    assert!((mean - 16.667).abs() < 1.5, "mean interval {mean:.2} ms");
    let st = &svc.status()[0];
    assert_eq!(st.state, SinkState::Live);
    assert!(st.stats.repeated > 0);
    svc.shutdown();
}

/// Logs create/destroy to prove destroy-before-create on a transport edit (OUT-35).
struct Named(u64, Arc<Mutex<Vec<String>>>);
impl VideoOut for Named {
    fn send(&mut self, _f: &Frame) -> Result<(), String> {
        Ok(())
    }
}
impl Drop for Named {
    fn drop(&mut self) {
        self.1.lock().unwrap().push(format!("destroy {}", self.0));
    }
}

#[test]
fn transport_edit_destroys_before_create_and_bumps_generation() {
    let svc = service();
    let events: Arc<Mutex<Vec<String>>> = Arc::default();
    let n = Arc::new(AtomicU64::new(0));
    let mk = |events: Arc<Mutex<Vec<String>>>, n: Arc<AtomicU64>| OutputKind::Paced {
        name: "Rhema".into(),
        rate: FrameRate::Fps30,
        factory: Arc::new(move || {
            let k = n.fetch_add(1, Relaxed) + 1;
            events.lock().unwrap().push(format!("create {k}"));
            Ok(Box::new(Named(k, events.clone())) as Box<dyn VideoOut>)
        }),
    };
    let cfg = OutputConfig { kind: mk(events.clone(), n.clone()), ..OutputConfig::tap(640, 360, AlphaMode::Straight) };
    let g1 = svc.configure(OutputId(1), cfg.clone()).unwrap();
    wait_for(Duration::from_secs(5), || (svc.status()[0].state == SinkState::Live).then_some(()));
    let g2 = svc.configure(OutputId(1), OutputConfig { width: 1280, height: 720, ..cfg }).unwrap();
    assert!(g2 > g1);
    wait_for(Duration::from_secs(5), || (events.lock().unwrap().len() >= 3).then_some(()));
    assert_eq!(*events.lock().unwrap(), vec!["create 1", "destroy 1", "create 2"]);
    let st = svc.status();
    assert_eq!(st[0].generation, g2, "status carries the current generation");
    let g3 = svc.stop(OutputId(1)).unwrap();
    assert!(g3 > g2);
    assert!(svc.status().is_empty());
    assert_eq!(events.lock().unwrap().last().unwrap(), "destroy 2", "stop never leaves an orphan sender");
    svc.shutdown();
}

#[test]
fn duplicate_ndi_names_and_bad_sizes_are_refused() {
    let svc = service();
    let log: Arc<Mutex<Vec<(Instant, u64, u64)>>> = Arc::default();
    let paced = OutputKind::Paced { name: "x".into(), rate: FrameRate::Fps30, factory: Arc::new(move || Ok(Box::new(Recorder(log.clone())) as Box<dyn VideoOut>)) };
    assert!(svc.configure(OutputId(9), OutputConfig { kind: paced, width: 4096, ..OutputConfig::tap(640, 360, AlphaMode::None) }).is_err());
    // NDI outputs without a runtime still register and report why they are not live.
    let opts = ServiceOptions { ndi: rhema_ndi::LoadOptions { explicit: Some("/nonexistent/libndi.dylib".into()), ..Default::default() }, ..Default::default() };
    let svc2 = OutputService::start(opts).unwrap();
    svc2.configure(OutputId(1), OutputConfig::ndi("Rhema Test", FrameRate::Fps30, 1280, 720)).unwrap();
    let err = svc2.configure(OutputId(2), OutputConfig::ndi("rhema test", FrameRate::Fps30, 1280, 720));
    assert!(matches!(err, Err(rhema_output::OutputError::DuplicateName(_))));
    svc.shutdown();
    svc2.shutdown();
}

const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";

fn esther(rev: u64) -> Arc<ProgramState> {
    let v = PassageRef::new(17, 8, 9).unwrap();
    let content = LiveContent::Scripture { passage: Passage::verse(v), book: None, primary: TranslationCode::new("KJV").unwrap(), secondary: None, verses: vec![LiveVerse { verse: v, primary: ESTHER_8_9.into(), secondary: None }] };
    Arc::new(ProgramState { live: Live { rev: PresentRev(rev), content, by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None })
}

/// OUT-07, OUT-08: each output splits for itself and all share one step. An output that has
/// nothing new to show is not drawn or sent anything.
#[test]
fn each_output_splits_a_long_verse_for_itself() {
    let svc = service();
    let mut tiny = rhema_program::Theme::lower_thirds();
    tiny.id = "narrow".into();
    tiny.primary.size *= 1.6;
    svc.set_themes([tiny]);
    let tap = |theme: &str, alpha| OutputConfig { theme: theme.into(), ..OutputConfig::tap(640, 360, alpha) };
    svc.configure(OutputId(1), tap(theme::CLASSIC_DARK, AlphaMode::None)).unwrap();
    svc.configure(OutputId(2), tap(theme::LOWER_THIRDS, AlphaMode::Straight)).unwrap();
    svc.submit(esther(5));
    let (full, lower) = (frame_for(&svc, OutputId(1), 5), frame_for(&svc, OutputId(2), 5));
    assert_eq!((full.pages, full.page, lower.page), (1, 0, 0), "the full screen keeps the whole verse");
    let two = lower.pages;
    assert!(two >= 2, "the lower third splits it");
    assert!(svc.wait_idle(Duration::from_secs(10)));
    let taken = |id| svc.latest_frame(OutputId(id));
    let _ = (taken(1), taken(2));

    // A third output that needs more parts changes nothing on the others.
    let before = svc.compositor().renders;
    svc.configure(OutputId(3), tap("narrow", AlphaMode::Straight)).unwrap();
    let third = frame_for(&svc, OutputId(3), 5);
    let many = third.pages;
    assert!(many > two, "{many} > {two}");
    assert!(svc.wait_idle(Duration::from_secs(10)));
    assert_eq!(svc.compositor().renders, before + 1, "only the new output was drawn");
    let p = svc.parts();
    assert_eq!((p.rev, p.of(OutputId(1)), p.of(OutputId(2)), p.of(OutputId(3))), (PresentRev(5), 1, two, many));

    for step in 1..many {
        let renders = svc.compositor().renders;
        svc.set_page(PresentRev(5), step as usize);
        let f = wait_for(Duration::from_secs(10), || taken(3).filter(|f| f.page == step));
        assert_eq!(f.present_rev, PresentRev(5));
        assert!(svc.wait_idle(Duration::from_secs(10)));
        let moved = u64::from(step < two);
        assert_eq!(svc.compositor().renders, renders + 1 + moved, "step {step}: only what changes is drawn");
        if step < two {
            assert_eq!(taken(2).unwrap().page, step);
        }
        // Nothing spills out of the lower third's band: above and below it stays transparent.
        for (x, y) in [(320, 359), (320, 100)] {
            assert_eq!(lower.pixel(x, y), Some([0, 0, 0, 0]));
        }
    }
    // The output with the most parts goes: the others stay as they are.
    let renders = svc.compositor().renders;
    svc.stop(OutputId(3));
    assert!(svc.wait_idle(Duration::from_secs(10)));
    assert_eq!(svc.compositor().renders, renders);

    // The next verse moves all of them at once, from its first part. A step asked for the old
    // verse is ignored.
    svc.submit(john(6));
    svc.set_page(PresentRev(5), 1);
    assert_eq!((frame_for(&svc, OutputId(1), 6).page, frame_for(&svc, OutputId(2), 6).page), (0, 0));
    // Going back begins with the last part: the first is never seen.
    let _ = (taken(1), taken(2));
    svc.submit_at(esther(7), usize::from(u16::MAX));
    assert_eq!(frame_for(&svc, OutputId(2), 7).page, two - 1);
    assert_eq!(frame_for(&svc, OutputId(1), 7).page, 0);
    svc.shutdown();
}

#[test]
fn projector_pixels_receive_the_frame() {
    let svc = service();
    let on_display = Arc::new(AtomicBool::new(false));
    let px = rune::Pixels::from_shared(4, 4, Arc::from(vec![0u8; 64]));
    svc.configure(OutputId(1), OutputConfig { theme: theme::MODERN_LIGHT.into(), ..OutputConfig::projector(px.clone(), on_display.clone(), 640, 360) }).unwrap();
    svc.submit(cleared(1, ClearMode::Background));
    wait_for(Duration::from_secs(20), || (svc.status()[0].stats.sent >= 1).then_some(()));
    assert_eq!(px.size(), (640, 360), "the compositor published straight into the shared Pixels");
    // Only a window that is on a display is an audience (OUT-60).
    assert_eq!((svc.status()[0].state.clone(), svc.has_audience()), (SinkState::Waiting, false));
    on_display.store(true, Relaxed);
    assert_eq!((svc.status()[0].state.clone(), svc.has_audience()), (SinkState::Live, true));
    // The last picture must not stay behind for the next window that opens on these pixels.
    svc.stop(OutputId(1));
    assert_eq!(px.size(), (1, 1));
    svc.shutdown();
}

#[test]
fn operator_monitor_taps_are_not_an_audience() {
    // OUT-60: only a projector window or an active NDI sender is an audience. The desk's Live
    // monitor is a tap; if it counted, the "go live with no audience?" question could never fire.
    let svc = service();
    svc.configure(OutputId(1), tap(AlphaMode::None, theme::CLASSIC_DARK)).unwrap();
    svc.submit(john(1));
    frame_for(&svc, OutputId(1), 1);
    assert_eq!(svc.status()[0].state, SinkState::Live, "the tap itself is running");
    assert!(!svc.has_audience(), "a monitor tap must not count as an audience");
    let log: Arc<Mutex<Vec<(Instant, u64, u64)>>> = Arc::default();
    let kind = OutputKind::Paced { name: "rec".into(), rate: FrameRate::Fps30, factory: Arc::new(move || Ok(Box::new(Recorder(log.clone())) as Box<dyn VideoOut>)) };
    svc.configure(OutputId(2), OutputConfig { kind, ..OutputConfig::tap(640, 360, AlphaMode::Straight) }).unwrap();
    wait_for(Duration::from_secs(5), || svc.has_audience().then_some(()));
    svc.stop(OutputId(2));
    assert!(!svc.has_audience(), "stopping the only sender leaves no audience");
    svc.shutdown();
}

/// Counts transports alive at once for one output.
struct Counted(Arc<std::sync::atomic::AtomicI64>);
impl VideoOut for Counted {
    fn send(&mut self, _f: &Frame) -> Result<(), String> {
        Ok(())
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        std::thread::sleep(Duration::from_millis(2)); // an SDK destroy takes a moment
        self.0.fetch_sub(1, Relaxed);
    }
}

#[test]
fn concurrent_operations_on_one_output_are_serialised() {
    // OUT-63 / OUT-35: operations on one output run one at a time. They used to interleave: one
    // caller detached and was still destroying the old sender while another already created the
    // next one, so two senders with the same NDI name were alive and NDI renamed the new one
    // "Name (2)" — the source the vision mixer is cued to disappears.
    let svc = Arc::new(service());
    let alive = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let most = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let cfg = || {
        let (alive, most) = (alive.clone(), most.clone());
        let kind = OutputKind::Paced {
            name: "Rhema".into(),
            rate: FrameRate::Fps60,
            factory: Arc::new(move || {
                most.fetch_max(alive.fetch_add(1, Relaxed) + 1, Relaxed);
                Ok(Box::new(Counted(alive.clone())) as Box<dyn VideoOut>)
            }),
        };
        OutputConfig { kind, ..OutputConfig::tap(64, 36, AlphaMode::None) }
    };
    // (A bounded number of rounds: these threads are busy, and other tests here measure timing.)
    let workers: Vec<_> = (0..3)
        .map(|t| {
            let (svc, cfg) = (svc.clone(), cfg());
            std::thread::spawn(move || {
                let mut last = None;
                for n in 1..=40u32 {
                    let generation = svc.configure(OutputId(1), cfg.clone()).unwrap();
                    assert!(last.is_none_or(|l| generation > l), "generations only grow");
                    last = Some(generation);
                    if t == 0 && n.is_multiple_of(7) {
                        svc.stop(OutputId(1));
                    }
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    assert_eq!(most.load(Relaxed), 1, "never two transports for one output at once");
    let final_gen = svc.configure(OutputId(1), cfg()).unwrap();
    assert_eq!(svc.status()[0].generation, final_gen, "the last operation owns the output");
    wait_for(Duration::from_secs(5), || (svc.status()[0].state == SinkState::Live).then_some(()));
    Arc::try_unwrap(svc).ok().expect("workers are done").shutdown();
    assert_eq!(alive.load(Relaxed), 0, "no orphan transport");
}

#[test]
fn an_ndi_name_is_reserved_while_its_output_is_still_starting() {
    // OUT-41: NDI source names are unique. The duplicate check used to skip an output whose
    // sender was not installed yet, so two outputs started at the same moment could both take
    // one name (and NDI would rename one of them "Name (2)").
    let opts = ServiceOptions { ndi: rhema_ndi::LoadOptions { explicit: Some("/nonexistent/libndi.dylib".into()), ..Default::default() }, ..Default::default() };
    let svc = Arc::new(OutputService::start(opts).unwrap());
    let clashes = Arc::new(AtomicU64::new(0));
    let workers: Vec<_> = [1u32, 2]
        .into_iter()
        .map(|id| {
            let (svc, clashes) = (svc.clone(), clashes.clone());
            std::thread::spawn(move || {
                for _ in 0..300 {
                    if svc.configure(OutputId(id), OutputConfig::ndi("Rhema Clash Test", FrameRate::Fps30, 64, 36)).is_ok() {
                        // This output holds the name now; the other must not be registered with it.
                        if svc.status().len() > 1 {
                            clashes.fetch_add(1, Relaxed);
                        }
                        svc.stop(OutputId(id));
                    }
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    assert_eq!(clashes.load(Relaxed), 0, "two outputs held the same NDI name at once");
    Arc::try_unwrap(svc).ok().expect("workers are done").shutdown();
}

#[test]
fn an_output_given_the_theme_of_another_shows_it_at_once() {
    let svc = service();
    for (id, theme) in [(1, theme::CLASSIC_DARK), (2, theme::MODERN_LIGHT)] {
        svc.configure(OutputId(id), tap(AlphaMode::None, theme)).unwrap();
    }
    svc.submit(cleared(1, ClearMode::Background));
    assert!(svc.wait_idle(Duration::from_secs(20)));
    let corner = |id| svc.latest_frame(OutputId(id)).unwrap().pixels[0];
    assert!(corner(1) < 128 && corner(2) > 128);
    // The picture it takes over may have been made before its own: tried both ways round.
    svc.restyle(OutputId(2), theme::CLASSIC_DARK, Default::default(), Default::default()).unwrap();
    assert!(svc.wait_idle(Duration::from_secs(20)));
    assert!(corner(2) < 128);
    svc.restyle(OutputId(2), theme::MODERN_LIGHT, Default::default(), Default::default()).unwrap();
    assert!(svc.wait_idle(Duration::from_secs(20)));
    assert!(corner(2) > 128);
    svc.restyle(OutputId(1), theme::MODERN_LIGHT, Default::default(), Default::default()).unwrap();
    svc.restyle(OutputId(2), theme::CLASSIC_DARK, Default::default(), Default::default()).unwrap();
    assert!(svc.wait_idle(Duration::from_secs(20)));
    assert!(corner(1) > 128 && corner(2) < 128);
    svc.restyle(OutputId(2), theme::MODERN_LIGHT, Default::default(), Default::default()).unwrap();
    assert!(svc.wait_idle(Duration::from_secs(20)));
    assert!(corner(2) > 128);
}
