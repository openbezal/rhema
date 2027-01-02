//! Sends known frames through the real OMT runtime and receives them in the same process. Uses
//! `sdk/omt/macos`, or the `libomt` file named by `RHEMA_OMT_RUNTIME`:
//! `cargo test -p rhema-omt --test loopback -- --ignored --nocapture`

use std::time::{Duration, Instant};

use rhema_omt::{Alpha, LoadOptions, OmtError, ReceivedFrame, Receiver, Sender, VideoFrame, loader, sources};

fn runtime() -> LoadOptions {
    let repo = || std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/omt/macos/libomt.dylib");
    LoadOptions { explicit: Some(std::env::var_os("RHEMA_OMT_RUNTIME").map_or_else(repo, Into::into)), ..LoadOptions::default() }
}

const W: u32 = 1280;
const H: u32 = 720;

/// Flat columns, as BGRA: the codec is lossy, so only flat areas have an exact expected colour.
const BARS: [[u8; 4]; 8] = [
    [255, 255, 255, 255],
    [255, 255, 255, 128],
    [0, 0, 255, 128],
    [0, 255, 0, 64],
    [255, 0, 0, 200],
    [30, 120, 210, 128],
    [0, 0, 0, 128],
    [0, 0, 0, 0],
];

fn bars() -> Vec<u8> {
    let bar = |x: u32| BARS[(x * BARS.len() as u32 / W) as usize];
    (0..H).flat_map(|_| (0..W).flat_map(bar)).collect()
}

/// Send `alpha` frames until one with that alpha arrives.
fn round_trip(tx: &mut Sender, rx: &mut Receiver, alpha: Alpha) -> ReceivedFrame {
    let px = bars();
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        tx.send(&VideoFrame { width: W, height: H, fps: 30, alpha, bgra: &px, metadata: Some(c"<rhema-frame revision=\"7\"/>") }).unwrap();
        if let Some(f) = rx.next_frame(Duration::from_millis(33))
            && f.alpha == alpha
        {
            return f;
        }
    }
    panic!("no {alpha:?} frame arrived");
}

#[test]
#[ignore = "needs the OMT runtime and a network stack; run explicitly"]
fn half_transparent_frames_come_back_with_size_colour_and_alpha() {
    let rt = loader::load(&runtime()).expect("OMT runtime");
    let mut tx = Sender::create(rt, &format!("Rhema OMT test {}", std::process::id())).unwrap();
    let address = tx.address();
    assert!(address.contains("Rhema OMT test"), "{address}");
    assert_eq!(tx.connections(), 0);

    let start = Instant::now();
    while !sources(rt).unwrap().contains(&address) {
        assert!(start.elapsed() < Duration::from_secs(20), "{address:?} is not listed");
        std::thread::sleep(Duration::from_millis(20));
    }

    let mut rx = Receiver::connect(rt, &address).unwrap();
    for alpha in [Alpha::Straight, Alpha::Premultiplied, Alpha::Opaque] {
        let f = round_trip(&mut tx, &mut rx, alpha);
        assert_eq!((f.width, f.height, f.fps), (W, H, (30, 1)));
        assert_eq!(f.bgra.len(), (W * H * 4) as usize);
        assert_eq!(f.metadata, "<rhema-frame revision=\"7\"/>");
        for (i, want) in BARS.iter().enumerate() {
            let x = (i as u32 * 2 + 1) * W / (BARS.len() as u32 * 2);
            let at = ((H / 2 * W + x) * 4) as usize;
            let got = &f.bgra[at..at + 4];
            println!("{alpha:?} bar {i}: sent {want:?} got {got:?}");
            let want_a = if alpha == Alpha::Opaque { 255 } else { want[3] };
            assert!(got[3].abs_diff(want_a) <= 2, "alpha of bar {i}: {got:?}, want {want_a}");
            for c in 0..3 {
                assert!(got[c].abs_diff(want[c]) <= 4, "colour of bar {i}: {got:?}, want {want:?}");
            }
        }
    }
    assert!(tx.connections() >= 1);

    assert_eq!(rt.shutdown(), Err(OmtError::InUse(2)), "not while in use");
    drop(rx);
    drop(tx);
    rt.shutdown().unwrap();
    assert_eq!(Sender::create(rt, "late").unwrap_err(), OmtError::ShutDown);
}
