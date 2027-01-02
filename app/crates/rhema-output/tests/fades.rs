//! Fades (OUT-13), through the public API with real drawing.

mod common;

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{black, cleared, john, wait_for, words};
use rhema_core::{ClearMode, LiveContent, PresentRev, ProgramState};
use rhema_output::{AlphaMode, Fault, Frame, KeyedBlack, Limits, Motion, OutputConfig, OutputId, OutputKind, OutputService, ServiceOptions, ThemeAssets};
use rhema_program::theme::{Background, ImageFit};
use rhema_program::{Rgba, Theme, Transition};

const A: OutputId = OutputId(1);
const B: OutputId = OutputId(2);
const SIZE: (u32, u32) = (640, 360);
const LONG: Duration = Duration::from_secs(60);
const ESTHER: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";

/// `base` twice: `<id>` fades and `<id>-cut` does not.
fn pair(id: &str, base: Theme, ms: u32) -> [Theme; 2] {
    let t = |id: String, transition| Theme { id: id.clone(), name: id, builtin: false, transition, ..base.clone() };
    [t(id.into(), Transition::Fade { ms }), t(format!("{id}-cut"), Transition::Cut)]
}

fn tap(theme: &str, alpha: AlphaMode) -> OutputConfig {
    OutputConfig { theme: theme.into(), ..OutputConfig::tap(SIZE.0, SIZE.1, alpha) }
}

struct Rig {
    svc: OutputService,
    /// Shows the cut picture of everything `A` fades to.
    cut: OutputService,
    last_cut: RefCell<Option<Arc<Frame>>>,
}

impl Rig {
    fn new(themes: &[Theme], theme: &str, alpha: AlphaMode) -> Rig {
        let start = |theme: &str| {
            let svc = OutputService::start(ServiceOptions::default()).unwrap();
            svc.set_themes(themes.to_vec());
            svc.configure(A, tap(theme, alpha)).unwrap();
            svc
        };
        let rig = Rig { svc: start(theme), cut: start(&format!("{}-cut", theme.trim_end_matches("-cut"))), last_cut: RefCell::default() };
        rig.settle(&john(1));
        rig
    }
    /// Show `state` and wait until the fade to it is over. Returns the cut picture.
    fn settle(&self, state: &Arc<ProgramState>) -> Arc<Frame> {
        self.svc.submit(state.clone());
        assert!(self.svc.wait_idle(LONG));
        self.svc.latest_frame(A);
        self.cut_of(state)
    }
    fn cut_of(&self, state: &Arc<ProgramState>) -> Arc<Frame> {
        self.cut.submit(state.clone());
        assert!(self.cut.wait_idle(LONG));
        self.last_cut()
    }
    fn last_cut(&self) -> Arc<Frame> {
        // Nothing new is sent when the picture is the same as before.
        let mut last = self.last_cut.borrow_mut();
        *last = self.cut.latest_frame(A).or(last.take());
        last.clone().unwrap()
    }
    /// Every picture from now until nothing moves, and when each came.
    fn watch(&self) -> Vec<(Instant, Arc<Frame>)> {
        watch(&self.svc, A, |_| false)
    }
}

/// The pictures of `id` until the fade is over or `enough`.
fn watch(svc: &OutputService, id: OutputId, mut enough: impl FnMut(&Frame) -> bool) -> Vec<(Instant, Arc<Frame>)> {
    let (mut seen, end) = (Vec::new(), Instant::now() + LONG);
    loop {
        let idle = svc.wait_idle(Duration::from_millis(1));
        if let Some(f) = svc.latest_frame(id) {
            seen.push((Instant::now(), f));
            if enough(&seen.last().unwrap().1) {
                return seen;
            }
        } else if idle && !seen.is_empty() {
            return seen;
        }
        assert!(Instant::now() < end, "never over");
    }
}

fn px(f: &Frame) -> &[[u8; 4]] {
    f.pixels.as_chunks::<4>().0
}
fn is_flat(f: &Frame, c: [u8; 4]) -> bool {
    px(f).iter().all(|p| *p == c)
}
/// How far `f` is from `from` to `to`, 0 to 1, by the channel that changes most.
fn progress(from: &Frame, to: &Frame, f: &Frame) -> f32 {
    let i = (0..to.pixels.len()).max_by_key(|&i| from.pixels[i].abs_diff(to.pixels[i])).unwrap();
    let (a, b, x) = (f32::from(from.pixels[i]), f32::from(to.pixels[i]), f32::from(f.pixels[i]));
    (x - a) / (b - a)
}
/// The largest difference between two pictures in any channel.
fn apart(a: &Frame, b: &Frame) -> u8 {
    a.pixels.iter().zip(b.pixels.iter()).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

#[test]
fn a_verse_melts_into_the_next_and_ends_exactly_as_a_cut() {
    let rig = Rig::new(&pair("t", Theme::classic_dark(), 600), "t", AlphaMode::None);
    let from = rig.cut_of(&john(1));
    let next = words(2, "Jesus wept.");
    let to = rig.cut_of(&next);
    rig.svc.submit(next);
    let seen = rig.watch();
    assert!(seen.len() > 10, "{} pictures", seen.len());
    let (first, last) = (&seen[0].1, seen.last().unwrap());
    assert_eq!((first.present_rev, first.motion), (PresentRev(2), Motion::None), "the first one is already the new verse");
    let start = progress(&from, &to, first);
    assert!(start > 0.0 && start < 0.5, "it shows a little of it: {start}");
    let took = last.1.ready_at - first.ready_at;
    assert!((400..640).contains(&took.as_millis()), "over in the time chosen: {took:?}");
    assert_eq!(last.1.pixels, to.pixels, "the last one is the cut picture, byte for byte");
    let mut before = 0.0;
    for (_, f) in &seen {
        let at = progress(&from, &to, f);
        assert!(at >= before, "it never goes back");
        before = at;
        for ((a, b), x) in from.pixels.iter().zip(to.pixels.iter()).zip(f.pixels.iter()) {
            let want = f32::from(*a) + (f32::from(*b) - f32::from(*a)) * at;
            assert!((f32::from(*x) - want).abs() < 2.5, "{a} to {b} is {x} at {at}");
            assert!(a != b || x == a, "what is the same on both sides stands still");
        }
    }
    let middle = seen.iter().filter(|(_, f)| (0.3..0.7).contains(&progress(&from, &to, f))).count();
    assert!(middle > 2, "{middle} pictures in the middle");
    // Then nothing is drawn or sent any more.
    let renders = rig.svc.compositor().renders;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.svc.compositor().renders, renders);
}

#[test]
fn a_theme_that_cuts_draws_each_change_once() {
    let rig = Rig::new(&pair("t", Theme::classic_dark(), 600), "t-cut", AlphaMode::None);
    let renders = rig.svc.compositor().renders;
    for state in [words(2, "Jesus wept."), black(&john(2)), cleared(3, ClearMode::Background)] {
        rig.svc.submit(state);
        assert_eq!(rig.watch().len(), 1);
    }
    assert_eq!(rig.svc.compositor().renders, renders + 3);
}
impl Rig {
    /// Press `next` when a fade has begun and check that it goes on from the pixels shown.
    fn interrupt(&self, first: Arc<ProgramState>, next: Arc<ProgramState>, ms: u32) -> Vec<(Instant, Arc<Frame>)> {
        let to = self.cut_of(&next);
        self.svc.submit(first);
        let mut n = 0;
        let before = watch(&self.svc, A, |_| {
            n += 1;
            n == 12
        });
        assert_eq!(before.len(), 12, "still on its way");
        let pressed = Instant::now();
        self.svc.submit(next.clone());
        let seen = self.watch();
        // (One more step of the old fade may be read after the press.)
        let at = seen.iter().position(|(_, f)| *f.pixels != *before[11].1.pixels && f.trace != before[11].1.trace).unwrap();
        let shown = if at == 0 { &before[11].1 } else { &seen[at - 1].1 };
        let (jump, whole) = (apart(shown, &seen[at].1), apart(shown, &to));
        assert!(jump <= whole / 3 + 2, "jumped by {jump} of {whole}");
        let last = &seen.last().unwrap().1;
        if next.black || matches!(next.live.content, LiveContent::Cleared(_)) {
            let took = last.ready_at - pressed;
            assert!(took < Duration::from_millis(u64::from(ms) + 40), "Clear and Black are over in time, from the press: {took:?}");
        }
        assert_eq!(last.pixels, to.pixels);
        // Straight there: never back towards what was given up.
        let mut left = u32::MAX;
        for (_, f) in &seen[at..] {
            let now: u32 = f.pixels.iter().zip(to.pixels.iter()).map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
            assert!(now <= left, "it never goes away from the new picture");
            left = now;
        }
        seen
    }
}

#[test]
fn a_press_during_a_fade_goes_on_from_the_pixels_on_screen() {
    let rig = Rig::new(&pair("t", Theme::classic_dark(), 500), "t", AlphaMode::None);
    let verse = words(2, "Jesus wept.");
    rig.interrupt(verse.clone(), words(3, "Rejoice evermore."), 500);
    // Black during a verse's fade, then Black taken off half way.
    let seen = rig.interrupt(words(4, "Pray without ceasing."), black(&words(4, "Pray without ceasing.")), 500);
    assert!(is_flat(&seen.last().unwrap().1, [0, 0, 0, 255]));
    rig.settle(&john(5));
    rig.interrupt(black(&john(5)), john(5), 500);
    // Clear during a fade in.
    rig.interrupt(words(6, "Jesus wept."), cleared(7, ClearMode::Background), 500);
    let seen = rig.interrupt(john(8), cleared(9, ClearMode::Black), 500);
    assert!(is_flat(&seen.last().unwrap().1, [0, 0, 0, 255]));
}

#[test]
fn a_new_part_of_a_long_verse_fades_too() {
    let rig = Rig::new(&pair("t", Theme { overflow: Default::default(), primary: rhema_program::theme::TextSpec::new(120.0, 500.0, Rgba::WHITE), ..Theme::classic_dark() }, 300), "t", AlphaMode::None);
    rig.settle(&words(2, ESTHER));
    assert!(rig.svc.parts().of(A) > 1);
    rig.svc.set_page(PresentRev(2), 1);
    let seen = rig.watch();
    assert!(seen.len() > 5 && seen.iter().all(|(_, f)| f.page == 1), "{}", seen.len());
    rig.cut.set_page(PresentRev(2), 1);
    assert!(rig.cut.wait_idle(LONG));
    assert_eq!(seen.last().unwrap().1.pixels, rig.last_cut().pixels);
}

#[test]
fn over_nothing_the_words_and_their_box_only_grow_solid() {
    for alpha in [AlphaMode::Straight, AlphaMode::Premultiplied] {
        let rig = Rig::new(&pair("low", Theme::lower_thirds(), 500), "low", alpha);
        rig.settle(&cleared(2, ClearMode::Transparent));
        let to = rig.cut_of(&john(3));
        rig.svc.submit(john(3));
        let seen = rig.watch();
        assert!(seen.len() > 8);
        for (_, f) in &seen {
            let solid = px(f).iter().zip(px(&to)).find(|(_, t)| t[3] == 0xd9).map(|(p, _)| f32::from(p[3]) / 217.0).unwrap();
            for (p, t) in px(f).iter().zip(px(&to)) {
                let want = f32::from(t[3]) * solid;
                assert!((f32::from(p[3]) - want).abs() < 1.6, "{p:?} on the way to {t:?} at {solid}");
                for i in 0..3 {
                    match alpha {
                        // The colour is the final one from the start: no dark edge.
                        AlphaMode::Straight => assert!(p[3] == 0 || p[i] == t[i], "{p:?} to {t:?}"),
                        _ => assert!((f32::from(p[i]) - f32::from(t[i]) * solid).abs() < 1.6 && p[i] <= p[3], "{p:?} to {t:?}"),
                    }
                }
            }
        }
        assert_eq!(seen.last().unwrap().1.pixels, to.pixels);
        // From one verse to the next the box both have does not dip.
        let from = to;
        let to = rig.cut_of(&words(4, "For God so loved the earth (4)."));
        rig.svc.submit(words(4, "For God so loved the earth (4)."));
        let same: Vec<usize> = (0..px(&to).len()).filter(|&i| px(&from)[i] == px(&to)[i]).collect();
        assert!(same.iter().filter(|&&i| px(&to)[i][3] == 0xd9).count() > 1000);
        for (_, f) in rig.watch() {
            assert!(same.iter().all(|&i| px(&f)[i] == px(&to)[i]));
        }
        // Black takes the words away to nothing, and Clear after it changes nothing.
        rig.svc.submit(black(&john(4)));
        let seen = rig.watch();
        assert!(seen.len() > 8 && is_flat(&seen.last().unwrap().1, [0; 4]));
        let renders = rig.svc.compositor().renders;
        rig.svc.submit(cleared(5, ClearMode::Transparent));
        assert!(rig.svc.wait_idle(LONG));
        assert!(rig.svc.compositor().renders <= renders + 1, "no fade between two pictures that are the same");
    }
}

#[test]
fn a_new_theme_fades_in_with_its_own_setting() {
    let [night, night_cut] = pair("night", Theme::classic_dark(), 300);
    let [day, day_cut] = pair("day", Theme::modern_light(), 300);
    let rig = Rig::new(&[night, night_cut, day.clone(), day_cut.clone()], "night", AlphaMode::None);
    rig.svc.restyle(A, "day", Default::default(), KeyedBlack::Opaque).unwrap();
    let seen = rig.watch();
    rig.cut.restyle(A, "day-cut", Default::default(), KeyedBlack::Opaque).unwrap();
    assert!(rig.cut.wait_idle(LONG));
    let to = rig.last_cut();
    assert!(seen.len() > 5, "{}", seen.len());
    assert_eq!(seen.last().unwrap().1.pixels, to.pixels);
    // Saving the theme on screen with another colour.
    let edited = |t: &Theme| Theme { rev: 9, background: Background::Solid { color: Rgba::rgb(0x305070) }, ..t.clone() };
    rig.svc.set_themes([edited(&day), day_cut.clone()]);
    assert!(rig.watch().len() > 5);
    // To a theme that cuts, and an output that has only just been opened: at once.
    rig.svc.restyle(A, "day-cut", Default::default(), KeyedBlack::Opaque).unwrap();
    assert_eq!(rig.watch().len(), 1);
    rig.svc.configure(B, tap("day", AlphaMode::Straight)).unwrap();
    assert_eq!(watch(&rig.svc, B, |_| false).len(), 1);
}

#[test]
fn the_preview_never_waits_for_a_fade() {
    let svc = OutputService::start(ServiceOptions { cuts_only: true, ..ServiceOptions::default() }).unwrap();
    svc.set_themes(pair("t", Theme::classic_dark(), 1000));
    svc.configure(A, tap("t", AlphaMode::None)).unwrap();
    svc.submit(john(1));
    watch(&svc, A, |_| false);
    svc.submit(words(2, "Jesus wept."));
    assert_eq!(watch(&svc, A, |_| false).len(), 1);
}

/// The desk's own pictures follow in larger steps, and never stop short of the end.
#[test]
fn a_monitor_ends_on_the_finished_picture() {
    let svc = OutputService::start(ServiceOptions::default()).unwrap();
    svc.set_themes(pair("t", Theme::classic_dark(), 300));
    svc.configure(A, tap("t", AlphaMode::None)).unwrap();
    svc.configure(B, OutputConfig { kind: OutputKind::Monitor(rune::Pixels::default()), ..tap("t", AlphaMode::None) }).unwrap();
    let last = |id: OutputId| svc.status().iter().find(|s| s.id == id).map(|s| (s.stats.sent, s.stats.last_rev)).unwrap();
    for rev in 1..8 {
        let before = (last(A).0, last(B).0);
        svc.submit(words(rev, ["Jesus wept.", "Rejoice evermore."][rev as usize % 2]));
        assert!(svc.wait_idle(LONG));
        assert_eq!(last(A).1, last(B).1, "the last picture of the fade reached both");
        let (out, desk) = (last(A).0 - before.0, last(B).0 - before.1);
        assert!(rev == 1 || (desk > 3 && desk < out), "{desk} pictures on the desk, {out} on the output");
    }
}

fn bar_theme(ms: u32) -> [Theme; 2] {
    let background = Background::Video { asset: "clip".into(), fit: ImageFit::Stretch, brightness: 1.0, tint: None, fallback: Rgba::rgb(0x187020), source: None };
    pair("clip", Theme { background, ..Theme::classic_dark() }, ms)
}

fn with_bar(limits: Limits, ms: u32) -> OutputService {
    let svc = OutputService::start(ServiceOptions { limits, ..ServiceOptions::default() }).unwrap();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bar.mp4");
    let themes = bar_theme(ms).into_iter().chain(pair("low", Theme::lower_thirds(), ms));
    svc.change_themes(themes, ThemeAssets { videos: vec![("clip".into(), file)], images: vec![] }, None);
    svc.configure(A, tap("clip", AlphaMode::None)).unwrap();
    svc.submit(john(1));
    // Playing, and the fade from nothing to it is over.
    wait_for(LONG, || svc.latest_frame(A).filter(|f| f.motion == Motion::Video && f.present_rev == PresentRev(1) && bar(f) > 0.05));
    svc
}

/// How far the bar in the test video has grown, 0 to 1, read above the words.
fn bar(f: &Frame) -> f32 {
    row(f).iter().filter(|q| q[0] > 128).count() as f32 / f.width as f32
}
fn row(f: &Frame) -> &[[u8; 4]] {
    &px(f)[f.width as usize * 3..][..f.width as usize]
}

#[test]
fn a_video_plays_on_through_a_fade_without_a_ghost() {
    let svc = with_bar(Limits::default(), 700);
    let texts = ["Jesus wept.", "Rejoice evermore.", "Pray without ceasing."];
    let (mut last, mut shown) = (None::<(Instant, f32)>, Vec::new());
    for i in 0..9u64 {
        let state = if i % 3 == 2 { cleared(i + 2, ClearMode::Background) } else { words(i + 2, texts[i as usize % 3]) };
        svc.submit(state);
        // Every other one is interrupted half way.
        let end = Instant::now() + Duration::from_millis(if i % 2 == 0 { 350 } else { 900 });
        let mut first = true;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
            let Some(f) = svc.latest_frame(A) else { continue };
            let (now, at) = (Instant::now(), bar(&f));
            if let Some((t, was)) = last {
                let moved = (at - was).rem_euclid(0.9375);
                assert!(moved < 0.1 + (now - t).as_secs_f32(), "from {was} to {at} in {:?}", now - t);
            }
            last = Some((now, at));
            if f.motion == Motion::Fade {
                // Two moments of the video on top of each other would leave a third colour.
                let grey = row(&f).iter().filter(|p| (60..190).contains(&p[0])).count();
                assert!(grey <= 6, "{grey} pixels between the two colours of the video");
                shown.push(at);
            } else if first && f.motion == Motion::None && f.present_rev == PresentRev(i + 2) {
                first = false;
            }
        }
        assert!(!first, "press {i} had a first picture of its own");
    }
    shown.dedup();
    assert!(shown.len() > 25, "it moved {} times during the fades", shown.len());
    svc.shutdown();
}

#[test]
fn words_over_a_video_melt_and_then_it_costs_what_it_did() {
    let svc = with_bar(Limits::default(), 600);
    let of = |f: &Frame| px(f)[f.width as usize * 100..].iter().filter(|p| p[1] > 200 && p[0] > 200).count();
    svc.submit(cleared(2, ClearMode::Background));
    watch(&svc, A, |f| f.motion != Motion::Fade && f.present_rev.0 == 2 && f.trace > 0 && of(f) == 0);
    std::thread::sleep(Duration::from_millis(700));
    svc.submit(words(3, "Jesus wept."));
    let seen = watch(&svc, A, |f| f.motion == Motion::Video && f.present_rev.0 == 3);
    let fading: Vec<_> = seen.iter().filter(|(_, f)| f.motion == Motion::Fade).collect();
    assert!(fading.len() > 5, "{}", fading.len());
    let (n, t) = (svc.compositor().renders, Instant::now());
    std::thread::sleep(Duration::from_secs(1));
    let rate = (svc.compositor().renders - n) as f64 / t.elapsed().as_secs_f64();
    assert!(rate < 34.0, "{rate} pictures a second once it is over");
    svc.shutdown();
}

/// A fade must never leave Clear or Black half way, even when drawing hangs in the middle.
#[test]
fn clear_is_finished_by_the_watchdog_when_a_fade_gets_stuck() {
    let limits = Limits { clear: Duration::from_millis(150), report: Duration::from_millis(600), restart: Duration::from_secs(60), first: Duration::from_secs(60) };
    let svc = with_bar(limits, 600);
    svc.configure(B, tap("low", AlphaMode::Straight)).unwrap();
    wait_for(LONG, || svc.latest_frame(B).filter(|f| !is_flat(f, [0; 4])));
    std::thread::sleep(Duration::from_millis(100));
    let pressed = Instant::now();
    svc.submit(cleared(2, ClearMode::Transparent));
    wait_for(LONG, || svc.latest_frame(B).filter(|f| f.motion == Motion::Fade));
    // The next words or video to be drawn hang.
    svc.inject(Fault::Stall(Duration::from_secs(3)));
    let mut last = None;
    while pressed.elapsed() < Duration::from_millis(1100) {
        last = svc.latest_frame(B).or(last);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(is_flat(&last.unwrap(), [0; 4]), "gone in time");
    // And nothing brings the old words back when drawing works again.
    while pressed.elapsed() < Duration::from_secs(5) {
        if let Some(f) = svc.latest_frame(B) {
            assert!(is_flat(&f, [0; 4]), "words again after the Clear");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    svc.shutdown();
}

/// A picture that cannot be drawn is held; it is never two verses on top of each other.
#[test]
fn a_verse_that_cannot_be_drawn_lets_the_running_fade_finish() {
    let rig = Rig::new(&pair("t", Theme::classic_dark(), 600), "t", AlphaMode::None);
    let to = rig.cut_of(&words(2, "Jesus wept."));
    rig.svc.submit(words(2, "Jesus wept."));
    let mut n = 0;
    watch(&rig.svc, A, |_| {
        n += 1;
        n == 5
    });
    for _ in 0..200 {
        rig.svc.inject(Fault::Error);
    }
    rig.svc.submit(john(3));
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(rig.svc.latest_frame(A).unwrap().pixels, to.pixels);
    // Black still fades from there, with no graphics device.
    rig.svc.submit(black(&john(3)));
    let seen = rig.watch();
    assert!(seen.len() > 5 && is_flat(&seen.last().unwrap().1, [0, 0, 0, 255]));
}
