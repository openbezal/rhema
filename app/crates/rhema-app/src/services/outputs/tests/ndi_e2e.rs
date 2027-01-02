//! The real thing: the desk presents a verse, and a receiver on this machine sees it, then the
//! Clear, and nothing old after it. Sends only a clearly named test source.
//! `RHEMA_NDI_RUNTIME=… cargo test -p rhema-app --release ndi_e2e -- --ignored --nocapture`

use rhema_ndi::{Finder, Receiver, loader};
use rhema_output::metadata_attr;

use super::*;

pub fn runtime() -> LoadOptions {
    let repo = || std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/ndi/macos/libndi.dylib");
    LoadOptions { explicit: Some(std::env::var_os("RHEMA_NDI_RUNTIME").map_or_else(repo, Into::into)), ..LoadOptions::default() }
}

const SOURCE: &str = "Rhema App Test (safe to ignore)";

#[test]
#[ignore = "needs the NDI runtime and a network stack; run explicitly"]
fn a_verse_and_its_clear_reach_a_real_receiver_through_the_app() {
    let rt = loader::load(&runtime()).expect("NDI runtime");
    let mut d = desk_with(with(vec![OutputSpec { see_through: true, ..ndi(1, SOURCE, theme::LOWER_THIRDS) }]), false);
    d.on_air();
    assert_eq!(d.state(1), OutputState::Live);

    let mut finder = Finder::new(rt, true).unwrap();
    let end = Instant::now() + LONG;
    let found = loop {
        if let Some(s) = finder.sources(Duration::from_millis(500)).into_iter().find(|s| s.name.contains(SOURCE)) {
            break s;
        }
        assert!(Instant::now() < end, "the source never appeared");
    };
    let mut rx = Receiver::connect(rt, &found, "Rhema App Test Receiver").unwrap();
    // The next frame for Live revision `rev`: when it came, and whether it has any words.
    let mut wait_for = |rev: u64| {
        let end = Instant::now() + LONG;
        loop {
            assert!(Instant::now() < end, "revision {rev} never arrived");
            let Some(f) = rx.capture(Duration::from_millis(200)) else { continue };
            let got = f.metadata.as_deref().and_then(|m| metadata_attr(m, "present")).and_then(|r| r.parse::<u64>().ok());
            if got == Some(rev) {
                return (Instant::now(), f.data.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
            }
        }
    };
    d.act(Action::PresentPassage(john(16)));
    let rev = d.rev();
    assert!(wait_for(rev).1, "the verse is there");
    d.until("the desk sees the receiver", |d| d.rt.state.outputs.status_line(OutputId(1)) == "Sending · 1 receiver");

    let (mut verse, mut clear) = (Vec::new(), Vec::new());
    for v in 17..27 {
        let t = Instant::now();
        d.act(Action::PresentPassage(john(v)));
        let (at, words) = wait_for(d.rev());
        assert!(words);
        verse.push(at - t);
        let t = Instant::now();
        d.act(Action::Clear);
        let (at, words) = wait_for(d.rev());
        assert!(!words, "Clear is fully transparent");
        clear.push(at - t);
    }
    let rev = d.rev().to_string();
    let end = Instant::now() + Duration::from_secs(1);
    let mut after = 0;
    while Instant::now() < end {
        if let Some(f) = rx.capture(Duration::from_millis(100)) {
            assert_eq!(f.metadata.as_deref().and_then(|m| metadata_attr(m, "present")), Some(rev.as_str()), "nothing old after Clear");
            assert!(f.data.as_chunks::<4>().0.iter().all(|p| p[3] == 0));
            after += 1;
        }
    }
    assert!(after > 5, "the feed keeps running after Clear");
    verse.sort();
    clear.sort();
    println!("desk action -> NDI receiver: verse median {:?} max {:?}; Clear median {:?} max {:?}; {after} frames after the last Clear, none stale", verse[5], verse[9], clear[5], clear[9]);
    d.update(|s| {
        desk::set_enabled(s, OutputId(1), false);
        desk::answer(s, true);
    });
    d.until("the source is gone", |d| d.svc.status().iter().all(|s| s.id != OutputId(1)));
}
