//! Several outputs at once, each with its own look: they never disturb each other.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Sent, cleared, john, wait_for};
use rhema_core::{ClearMode, OutputId};
use rhema_output::{AlphaMode, FrameRate, OutputConfig, OutputKind, OutputService, ServiceOptions, SinkState};
use rhema_program::theme;

const LONG: Duration = Duration::from_secs(30);

#[test]
fn three_outputs_with_different_themes_run_independently() {
    let svc = Arc::new(OutputService::start(ServiceOptions::default()).unwrap());
    let outs = [Sent::default(), Sent::default(), Sent::default()];
    let looks = [(theme::CLASSIC_DARK, AlphaMode::None), (theme::LOWER_THIRDS, AlphaMode::Straight), (theme::MODERN_LIGHT, AlphaMode::None)];
    for (i, (out, (theme, alpha))) in outs.iter().zip(looks).enumerate() {
        svc.configure(OutputId(i as u32 + 1), out.output(theme, alpha)).unwrap();
    }
    svc.submit(john(1));
    wait_for(LONG, || outs.iter().all(|o| o.last().is_some_and(|l| l.1 == 1) && o.has_words()).then_some(()));
    let first: Vec<_> = outs.iter().map(|o| o.last().unwrap().0).collect();
    assert!(first[0] != first[1] && first[1] != first[2] && first[0] != first[2], "each has its own look");
    assert!(svc.wait_idle(LONG));

    // Edit the second over and over (stop + start, and theme changes) while the others send.
    let started = Instant::now();
    let (n0, n2) = (outs[0].len(), outs[2].len());
    let mut edits = 0;
    while started.elapsed() < Duration::from_millis(1500) {
        let size = if edits % 2 == 0 { (640, 360) } else { (320, 180) };
        svc.configure(OutputId(2), OutputConfig { width: size.0, height: size.1, ..outs[1].output(theme::LOWER_THIRDS, AlphaMode::Straight) }).unwrap();
        svc.restyle(OutputId(2), if edits % 2 == 0 { theme::CLASSIC_DARK } else { theme::LOWER_THIRDS }, Default::default(), Default::default()).unwrap();
        edits += 1;
        std::thread::sleep(Duration::from_millis(50));
    }
    // One that cannot start at all.
    let broken = OutputKind::Paced { name: "broken".into(), rate: FrameRate::Fps30, factory: Arc::new(|| Err("no network".into())) };
    svc.configure(OutputId(4), OutputConfig { kind: broken, ..OutputConfig::tap(320, 180, AlphaMode::None) }).unwrap();
    wait_for(LONG, || matches!(&svc.status()[3].state, SinkState::Error(e) if e == "no network").then_some(()));
    let expect = (started.elapsed().as_secs_f64() * 30.0) as usize;
    for (out, before) in [(&outs[0], n0), (&outs[2], n2)] {
        let sent = out.len() - before;
        assert!(sent + 8 >= expect, "kept sending during {edits} edits: {sent} of about {expect}");
        let log = out.0.lock().unwrap();
        assert!(log[before..].iter().all(|f| f.2 == 1), "and always the same verse");
        let gap = log[before..].windows(2).map(|w| w[1].0 - w[0].0).max().unwrap();
        assert!(gap < Duration::from_millis(250), "longest gap {gap:?}");
    }

    // Clear reaches every running output, and nothing stale follows it anywhere.
    svc.submit(cleared(2, ClearMode::Transparent));
    wait_for(LONG, || outs.iter().all(|o| o.last().is_some_and(|l| l.1 == 2)).then_some(()));
    assert!(outs[1].is_flat([0; 4]) && outs[2].is_flat([0xf4, 0xf2, 0xee, 255]) && outs[0].last().unwrap().0 != first[0]);
    std::thread::sleep(Duration::from_millis(300));
    for o in &outs {
        let log = o.0.lock().unwrap();
        let at = log.iter().position(|f| f.2 == 2).unwrap();
        assert!(log[at..].iter().all(|f| f.2 == 2));
    }

    // Stopping one leaves the others live.
    svc.stop(OutputId(1));
    svc.submit(john(3));
    wait_for(LONG, || (outs[1].last()?.1 == 3 && outs[2].last()?.1 == 3).then_some(()));
    assert_eq!(outs[0].last().unwrap().1, 2, "the stopped one got nothing more");
    Arc::try_unwrap(svc).ok().unwrap().shutdown();
}

/// Outputs of one size are drawn on the same stage, one after another: nothing of one may show on
/// another.
#[test]
fn outputs_of_one_size_look_exactly_as_they_do_alone() {
    let looks = [(theme::CLASSIC_DARK, AlphaMode::None), (theme::LOWER_THIRDS, AlphaMode::Straight), (theme::MODERN_LIGHT, AlphaMode::None)];
    let pictures = |looks: &[(&str, AlphaMode)]| {
        let svc = OutputService::start(ServiceOptions { cuts_only: true, ..ServiceOptions::default() }).unwrap();
        for (i, (theme, alpha)) in (1..).zip(looks) {
            svc.configure(OutputId(i), OutputConfig { theme: (*theme).into(), ..OutputConfig::tap(640, 360, *alpha) }).unwrap();
        }
        let mut all = Vec::new();
        for state in [john(1), john(2), cleared(3, ClearMode::Background), john(4)] {
            svc.submit(state);
            assert!(svc.wait_idle(LONG));
            all.push((1..).zip(looks).map(|(i, _)| svc.latest_frame(OutputId(i)).unwrap().pixels.clone()).collect::<Vec<_>>());
        }
        svc.shutdown();
        all
    };
    let together = pictures(&looks);
    for (i, look) in looks.iter().enumerate() {
        for (step, (alone, all)) in pictures(&[*look]).iter().zip(&together).enumerate() {
            assert!(alone[0] == all[i], "{} at step {step}", look.0);
        }
    }
}

/// Outputs start and stop on their own threads. One that starts must never drop out of the list
/// because another one's older list was handed over later: it would look live, and never get a
/// Clear.
#[test]
fn outputs_started_at_the_same_moment_all_get_the_picture() {
    let svc = OutputService::start(ServiceOptions::default()).unwrap();
    for round in 1..=150u64 {
        let go = std::sync::Barrier::new(8);
        std::thread::scope(|s| {
            for i in 1..=8 {
                let (svc, go) = (&svc, &go);
                s.spawn(move || {
                    go.wait();
                    svc.configure(OutputId(i), OutputConfig::tap(64, 36, AlphaMode::None)).unwrap();
                });
            }
        });
        svc.submit(cleared(round, ClearMode::Black));
        assert!(svc.wait_idle(LONG));
        for i in 1..=8 {
            assert!(svc.latest_frame(OutputId(i)).is_some(), "round {round}: output {i} got no picture");
        }
    }
}

/// A verse that could not be drawn is tried again without the operator doing anything.
#[test]
fn a_failed_verse_is_drawn_as_soon_as_drawing_works_again() {
    let svc = OutputService::start(ServiceOptions::default()).unwrap();
    let out = Sent::default();
    svc.configure(OutputId(1), out.output(theme::CLASSIC_DARK, AlphaMode::None)).unwrap();
    svc.submit(john(1));
    wait_for(LONG, || out.last().filter(|l| l.1 == 1));
    // The theme, the plain theme, and the plain theme on a fresh graphics device all fail.
    for _ in 0..3 {
        svc.inject(rhema_output::Fault::Error);
    }
    svc.submit(john(2));
    assert!(svc.wait_idle(LONG));
    assert!(svc.health().problem.is_some() && out.last().unwrap().1 == 1);
    wait_for(LONG, || out.last().filter(|l| l.1 == 2));
    wait_for(LONG, || svc.health().problem.is_none().then_some(()));
}
