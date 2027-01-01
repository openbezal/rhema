//! Manual check against real hardware: `cargo test -p rhema-audio -- --ignored --nocapture`.

use std::time::{Duration, Instant};

use rhema_audio::{CaptureConfig, CaptureEvent, Capturer, CpalBackend, MeterReading};

#[test]
#[ignore = "needs a microphone"]
fn capture_three_seconds_from_default_mic() {
    let capturer = Capturer::new(CpalBackend);
    for d in capturer.devices().expect("device list") {
        println!(
            "{}{} — {} ch @ {} Hz [{}:{}]",
            if d.is_default { "* " } else { "  " },
            d.name(),
            d.key.channels,
            d.sample_rate,
            d.key.host.name(),
            d.key.stable_id
        );
    }
    let handle = capturer
        .start(CaptureConfig::default())
        .expect("capture start");
    println!("capturing from {}", handle.started_on().name());
    let frames = handle.frames();
    let events = handle.events();
    // A source can be silent at first: PulseAudio's pretend one finishes what it was already playing.
    let asked = Instant::now();
    frames.recv_timeout(Duration::from_secs(5)).expect("sound within 5 s");
    println!("first sound after {} ms", asked.elapsed().as_millis());
    let t = Instant::now();
    let mut count = 0u64;
    let mut nonzero = 0u64;
    while t.elapsed() < Duration::from_secs(3) {
        if let Ok(f) = frames.recv_timeout(Duration::from_millis(100)) {
            count += 1;
            if !f.digital_silence {
                nonzero += 1;
            }
        }
        for e in events.try_iter() {
            match e {
                CaptureEvent::Level(MeterReading::Level(l)) => {
                    println!(
                        "rms {:6.1} dBFS  peak {:6.1}  hold {:6.1}",
                        l.rms_dbfs, l.peak_dbfs, l.peak_hold_dbfs
                    )
                }
                other => println!("{other:?}"),
            }
        }
    }
    let (sent, dropped) = handle.frame_counts();
    handle.stop().expect("stop");
    println!("{count} frames received ({nonzero} with signal), {sent} sent, {dropped} dropped");
    assert!(
        count >= 140,
        "expected ~150 frames of 20 ms in 3 s, got {count}"
    );
}
