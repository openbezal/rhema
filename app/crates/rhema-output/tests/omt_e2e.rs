//! End-to-end OMT: compositor → paced sender → OMT → receiver in one process. The second test
//! uses `sdk/omt/macos`, or the `libomt` file named by `RHEMA_OMT_RUNTIME`:
//! `cargo test -p rhema-output --test omt_e2e -- --include-ignored --nocapture`

mod common;

use std::time::{Duration, Instant};

use common::{cleared, john, wait_for};
use rhema_core::ClearMode;
use rhema_omt::{Alpha, LoadOptions, ReceivedFrame, Receiver, Sender, loader};
use rhema_output::{AlphaMode, FrameRate, OutputConfig, OutputId, OutputService, ServiceOptions, SinkState, metadata_attr};
use rhema_program::theme;

const SIZE: (u32, u32) = (1280, 720);

fn runtime() -> LoadOptions {
    let repo = || std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/omt/macos/libomt.dylib");
    LoadOptions { explicit: Some(std::env::var_os("RHEMA_OMT_RUNTIME").map_or_else(repo, Into::into)), ..LoadOptions::default() }
}

/// The next frame of present revision `rev`.
fn frame_of(rx: &mut Receiver, rev: &str) -> ReceivedFrame {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if let Some(f) = rx.next_frame(Duration::from_millis(200))
            && metadata_attr(&f.metadata, "present") == Some(rev)
        {
            return f;
        }
    }
    panic!("revision {rev} never arrived");
}

#[test]
fn a_missing_runtime_is_shown_on_the_output_and_nothing_else_breaks() {
    if loader::get().is_some() || std::env::var_os("RHEMA_OMT_RUNTIME").is_some() {
        return; // the other test's runtime would be found
    }
    let svc = OutputService::start(ServiceOptions::default()).unwrap();
    let nowhere = LoadOptions { explicit: Some("/nonexistent/libomt".into()), ..Default::default() };
    svc.configure(OutputId(1), OutputConfig::omt("Rhema OMT", FrameRate::Fps30, 320, 180, nowhere)).unwrap();
    svc.configure(OutputId(2), OutputConfig::tap(320, 180, AlphaMode::Straight)).unwrap();
    svc.submit(john(1));
    wait_for(Duration::from_secs(20), || svc.latest_frame(OutputId(2)));
    let state = wait_for(Duration::from_secs(5), || svc.status().into_iter().find(|s| s.id == OutputId(1) && s.state != SinkState::Opening)).state;
    assert!(matches!(&state, SinkState::Error(e) if e.contains("/nonexistent/libomt")), "{state:?}");
    svc.shutdown();
}

#[test]
#[ignore = "needs the OMT runtime and a network stack; run explicitly"]
fn the_received_picture_is_the_composited_one() {
    let rt = loader::load(&runtime()).expect("OMT runtime");
    let name = format!("Rhema OMT e2e {}", std::process::id());
    // The library adds the computer's name; ask it for the full one.
    let address = Sender::create(rt, &name).unwrap().address();

    let svc = OutputService::start(ServiceOptions::default()).unwrap();
    let see_through = |cfg| OutputConfig { theme: theme::LOWER_THIRDS.into(), ..cfg };
    svc.configure(OutputId(1), see_through(OutputConfig::omt(&name, FrameRate::Fps30, SIZE.0, SIZE.1, runtime()))).unwrap();
    svc.configure(OutputId(2), see_through(OutputConfig::tap(SIZE.0, SIZE.1, AlphaMode::Straight))).unwrap();
    svc.submit(john(1));
    let mut rx = Receiver::connect(rt, &address).unwrap();

    assert!(svc.wait_idle(Duration::from_secs(20)), "the fade in never ended");
    let sent = wait_for(Duration::from_secs(5), || svc.latest_frame(OutputId(2)));
    let end = Instant::now() + Duration::from_secs(20);
    let got = loop {
        let f = frame_of(&mut rx, "1");
        if metadata_attr(&f.metadata, "revision") == Some(&sent.rev.0.to_string()) {
            break f;
        }
        assert!(Instant::now() < end, "the last picture never arrived");
    };
    assert_eq!((got.width, got.height, got.fps, got.alpha), (SIZE.0, SIZE.1, (30, 1), Alpha::Straight));

    // The codec is lossy and starts below its full quality, so hard edges may be off a little.
    // Colour is compared as it looks once keyed over black.
    let (mut worst_alpha, mut colour, mut soft) = (0u8, 0f64, 0u32);
    for (s, g) in sent.pixels.as_chunks::<4>().0.iter().zip(got.bgra.as_chunks::<4>().0) {
        worst_alpha = worst_alpha.max(s[3].abs_diff(g[3]));
        soft += (1..255).contains(&s[3]) as u32;
        let keyed = |c: u8, a: u8| c as f64 * a as f64 / 255.0;
        colour += (0..3).map(|c| (keyed(s[c], s[3]) - keyed(g[2 - c], g[3])).abs()).sum::<f64>() / 3.0;
    }
    let mean = colour / (SIZE.0 * SIZE.1) as f64;
    println!("{soft} half-transparent pixels; worst alpha error {worst_alpha}; mean keyed colour error {mean:.3}");
    assert!(soft > 500, "the words have soft edges");
    assert!(worst_alpha <= 48, "alpha error {worst_alpha}");
    assert!(mean < 1.0, "mean colour error {mean}");

    svc.submit(cleared(2, ClearMode::Transparent));
    let end = Instant::now() + Duration::from_secs(20);
    while frame_of(&mut rx, "2").bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
        assert!(Instant::now() < end, "Clear never became fully transparent");
    }
    let status = svc.status().into_iter().find(|s| s.id == OutputId(1)).unwrap();
    println!("{:?}", status.stats);
    assert_eq!((status.state, status.stats.last_error), (SinkState::Live, None));

    drop(rx);
    svc.shutdown();
    rt.shutdown().expect("the output released its sender");
}
