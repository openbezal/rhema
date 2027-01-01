//! Clear and Black reach every output whatever happens to drawing, and failures are reported
//! and recovered from.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::{Sent, black, cleared, john, wait_for, words};
use rhema_core::{ClearMode, OutputId, PresentRev};
use rhema_output::{AlphaMode, Fault, Limits, OutputConfig, OutputService, Problem, ServiceOptions};
use rhema_program::theme::{self, Background, Theme};
use rhema_program::Rgba;

const LONG: Duration = Duration::from_secs(60);

fn limits() -> Limits {
    Limits { clear: Duration::from_millis(150), report: Duration::from_millis(600), restart: Duration::from_secs(60), first: Duration::from_secs(60) }
}

fn service(limits: Limits) -> OutputService {
    OutputService::start(ServiceOptions { limits, ..ServiceOptions::default() }).unwrap()
}

/// A keyed and an opaque output, both showing a verse.
fn on_air(limits: Limits) -> (OutputService, Sent, Sent) {
    let svc = service(limits);
    let (keyed, opaque) = (Sent::default(), Sent::default());
    svc.configure(OutputId(1), keyed.output(theme::LOWER_THIRDS, AlphaMode::Straight)).unwrap();
    svc.configure(OutputId(2), opaque.output(theme::CLASSIC_DARK, AlphaMode::None)).unwrap();
    svc.submit(john(1));
    // (A theme background alone also has more than one colour, so look at the revision too.)
    wait_for(LONG, || (keyed.last()?.1 == 1 && opaque.last()?.1 == 1 && keyed.has_words() && opaque.has_words()).then_some(()));
    assert!(svc.wait_idle(LONG));
    (svc, keyed, opaque)
}

#[test]
fn clear_and_black_do_not_need_drawing_to_work() {
    let (svc, keyed, opaque) = on_air(limits());
    // Every draw from now on fails, and so does every fallback.
    for _ in 0..200 {
        svc.inject(Fault::Error);
    }
    svc.submit(john(2));
    assert!(svc.wait_idle(LONG));
    assert_eq!(svc.health().problem, Some(Problem::HoldingLastPicture), "the operator is told");
    assert_eq!(opaque.last().unwrap().1, 1, "the last picture is held");
    let t = Instant::now();
    svc.submit(cleared(3, ClearMode::Transparent));
    wait_for(LONG, || (keyed.is_flat([0; 4]) && opaque.last()?.1 == 3 && !opaque.has_words()).then_some(()));
    println!("Clear with drawing broken: {:?}", t.elapsed());
    // Black over a verse that cannot be drawn.
    svc.submit(john(4));
    svc.submit(black(&john(4)));
    wait_for(LONG, || (opaque.is_flat([0, 0, 0, 255]) && opaque.last()?.1 == 4).then_some(()));
    svc.shutdown();
}

#[test]
fn a_clear_that_shows_a_theme_background_falls_back_to_a_plain_colour() {
    let svc = service(limits());
    let mut gradient = Theme::classic_dark();
    gradient.id = "gradient".into();
    gradient.background = Background::Linear { angle_deg: 180.0, stops: vec![(0.0, Rgba::rgb(0x204060)), (1.0, Rgba::BLACK)] };
    svc.set_themes([gradient]);
    let out = Sent::default();
    svc.configure(OutputId(1), out.output("gradient", AlphaMode::None)).unwrap();
    svc.submit(john(1));
    wait_for(LONG, || (out.last()?.1 == 1).then_some(()));
    for _ in 0..200 {
        svc.inject(Fault::Panic);
    }
    svc.submit(cleared(2, ClearMode::Background));
    wait_for(LONG, || (out.last()?.1 == 2).then_some(()));
    assert!(out.is_flat([0x20, 0x40, 0x60, 255]), "no words left");
    svc.shutdown();
}

#[test]
fn a_crash_or_lost_graphics_device_is_recovered_from() {
    for fault in [Fault::Panic, Fault::LoseGpu] {
        let (svc, keyed, opaque) = on_air(limits());
        svc.inject(fault);
        svc.submit(john(2));
        wait_for(LONG, || (keyed.last()?.1 == 2 && opaque.last()?.1 == 2).then_some(()));
        assert!(keyed.has_words() && opaque.has_words(), "{fault:?}: both outputs show the new verse");
        assert!(svc.wait_idle(LONG));
        let h = svc.health();
        assert_eq!((h.problem, h.recoveries), (None, 1), "{fault:?}");
        svc.shutdown();
    }
}

#[test]
fn a_theme_that_fails_shows_the_verse_in_a_plain_one_and_says_so() {
    let (svc, keyed, _opaque) = on_air(limits());
    svc.stop(OutputId(2));
    svc.inject(Fault::Error);
    svc.submit(john(2));
    wait_for(LONG, || (keyed.last()?.1 == 2 && keyed.has_words()).then_some(()));
    assert!(svc.wait_idle(LONG));
    assert_eq!(svc.health().problem, Some(Problem::PlainTheme));
    svc.submit(john(3));
    assert!(svc.wait_idle(LONG));
    assert_eq!(svc.health().problem, None, "the warning goes away when drawing works again");
    svc.restyle(OutputId(1), "no.such.theme", Default::default(), Default::default()).unwrap();
    assert!(svc.wait_idle(LONG));
    assert_eq!(svc.health().problem, Some(Problem::PlainTheme), "a missing theme is reported");
    svc.shutdown();
}

#[test]
fn clear_gets_out_while_drawing_is_stuck_and_nothing_stale_follows() {
    let (svc, keyed, opaque) = on_air(limits());
    svc.inject(Fault::Stall(Duration::from_secs(3)));
    svc.submit(john(2));
    std::thread::sleep(Duration::from_millis(100));
    let t = Instant::now();
    svc.submit(cleared(3, ClearMode::Transparent));
    wait_for(Duration::from_secs(2), || (keyed.is_flat([0; 4]) && opaque.last()?.1 == 3).then_some(()));
    println!("Clear with drawing stuck: {:?}", t.elapsed());
    wait_for(Duration::from_secs(2), || (svc.health().problem == Some(Problem::NotResponding)).then_some(()));
    let from = keyed.len();
    assert!(svc.wait_idle(LONG));
    std::thread::sleep(Duration::from_millis(200));
    for out in [&keyed, &opaque] {
        let log = out.0.lock().unwrap();
        assert!(log[from.min(log.len())..].iter().all(|f| f.2 == 3), "the stuck picture arrived after the Clear");
    }
    assert_eq!(svc.health().problem, None);
    // The same verse again must be drawn again: outputs no longer show what was drawn before.
    svc.submit(john(4));
    wait_for(LONG, || (keyed.last()?.1 == 4 && opaque.last()?.1 == 4 && opaque.has_words()).then_some(()));
    svc.shutdown();
}

/// Without a graphics card the first picture can take longer than a stuck one is given.
#[test]
fn a_slow_first_picture_is_not_taken_for_a_stuck_one() {
    let limits = Limits { restart: Duration::from_millis(500), ..limits() };
    let svc = OutputService::start(ServiceOptions { limits, ..ServiceOptions::default() }).unwrap();
    svc.inject(Fault::Stall(Duration::from_secs(2)));
    svc.configure(OutputId(1), OutputConfig { theme: theme::LOWER_THIRDS.into(), ..OutputConfig::tap(320, 180, AlphaMode::Straight) }).unwrap();
    svc.submit(john(1));
    wait_for(Duration::from_secs(60), || svc.latest_frame(OutputId(1)).filter(|f| f.present_rev == PresentRev(1)));
    assert_eq!(svc.health().recoveries, 0);
    svc.shutdown();
}

#[test]
fn stuck_drawing_is_restarted_and_then_given_up_until_asked() {
    let quick = Limits { clear: Duration::from_millis(100), report: Duration::from_millis(300), restart: Duration::from_millis(3000), first: Duration::from_millis(3000) };
    let (svc, keyed, opaque) = on_air(quick);
    svc.inject(Fault::Stall(Duration::from_secs(8)));
    svc.submit(john(2));
    wait_for(LONG, || (keyed.last()?.1 == 2 && opaque.last()?.1 == 2).then_some(()));
    assert!(svc.health().recoveries >= 1);
    // Three more in a row: four restarts within a minute is one too many.
    for _ in 0..3 {
        svc.inject(Fault::Stall(Duration::from_secs(20)));
    }
    svc.submit(john(3));
    wait_for(Duration::from_secs(60), || (svc.health().problem == Some(Problem::Stopped)).then_some(()));
    svc.submit(cleared(4, ClearMode::Transparent));
    wait_for(Duration::from_secs(2), || (keyed.is_flat([0; 4]) && opaque.last()?.1 == 4).then_some(()));
    // "Try again", once the cause is gone.
    svc.redraw();
    svc.submit(john(5));
    let t = Instant::now();
    wait_for(Duration::from_secs(60), || (keyed.last()?.1 == 5 && opaque.last()?.1 == 5).then_some(()));
    println!("back after {:?}", t.elapsed());
    svc.shutdown();
}

#[test]
fn a_flood_of_changes_never_loses_the_last_one() {
    // Page, theme and image changes used to be thrown away when the command queue was full.
    let (svc, keyed, _opaque) = on_air(limits());
    let long = "In the beginning was the Word, and the Word was with God, and the Word was God. ".repeat(12);
    svc.submit(words(2, &long));
    assert!(svc.wait_idle(LONG));
    let pages = usize::from(svc.parts().of(OutputId(1)));
    assert!(pages > 2);
    svc.inject(Fault::Stall(Duration::from_millis(500)));
    svc.submit(words(3, &long));
    for n in 0..5000 {
        svc.set_page(PresentRev(3), n % (pages - 1));
        svc.set_image("x", rune::Pixels::from_shared(1, 1, Arc::from([0u8; 4])));
    }
    svc.set_page(PresentRev(3), pages - 1);
    // A page for something no longer on air changes nothing.
    svc.set_page(PresentRev(1), 0);
    assert!(svc.wait_idle(LONG));
    // An output that joins now is handed the picture the others show.
    svc.configure(OutputId(3), OutputConfig { theme: theme::LOWER_THIRDS.into(), ..OutputConfig::tap(320, 180, AlphaMode::Straight) }).unwrap();
    let f = wait_for(LONG, || svc.latest_frame(OutputId(3)));
    assert_eq!((f.present_rev, usize::from(f.page)), (PresentRev(3), pages - 1));
    assert!(keyed.has_words());
    svc.shutdown();
}

#[test]
fn words_that_cannot_fit_are_reported_for_the_output_that_cuts_them() {
    let changes = Arc::new(AtomicU64::new(0));
    let c = changes.clone();
    let svc = OutputService::start(ServiceOptions { on_change: Some(Arc::new(move || _ = c.fetch_add(1, Relaxed))), ..ServiceOptions::default() }).unwrap();
    svc.configure(OutputId(1), OutputConfig::tap(640, 360, AlphaMode::None)).unwrap();
    let mut one_page = Theme::lower_thirds();
    one_page.id = "one-page".into();
    one_page.overflow = theme::OverflowPolicy::Shrink;
    svc.set_themes([one_page]);
    svc.configure(OutputId(2), OutputConfig { theme: "one-page".into(), ..OutputConfig::tap(640, 360, AlphaMode::Straight) }).unwrap();
    svc.submit(john(1));
    assert!(svc.wait_idle(LONG));
    assert_eq!(svc.health().cut_off, vec![]);
    let seen = changes.load(Relaxed);
    // One long word: no page split can help the lower third.
    svc.submit(words(2, &"Mahershalalhashbaz".repeat(12)));
    assert!(svc.wait_idle(LONG));
    assert!(svc.health().cut_off.contains(&OutputId(2)), "{:?}", svc.health());
    wait_for(LONG, || (changes.load(Relaxed) > seen).then_some(()));
    svc.submit(cleared(3, ClearMode::Transparent));
    assert!(svc.wait_idle(LONG));
    assert_eq!(svc.health().cut_off, vec![]);
    svc.shutdown();
}

#[test]
fn fade_reaches_every_output_and_never_brings_words_back() {
    let (svc, keyed, opaque) = on_air(limits());
    let full = opaque.last().unwrap().0;
    let bright = |p: &[u8]| p.as_chunks::<4>().0.iter().map(|q| q[0] as u32).max().unwrap();
    svc.set_fade(500);
    assert!(svc.wait_idle(LONG));
    wait_for(LONG, || (bright(&opaque.last()?.0) < bright(&full) * 2 / 3).then_some(()));
    svc.set_fade(0);
    wait_for(LONG, || (keyed.last()?.0.as_chunks::<4>().0.iter().all(|q| q[3] == 0) && opaque.is_flat([0, 0, 0, 255])).then_some(()));
    svc.submit(cleared(2, ClearMode::Transparent));
    svc.set_fade(1000);
    wait_for(LONG, || (keyed.is_flat([0; 4]) && keyed.last()?.1 == 2).then_some(()));
    svc.shutdown();
}
