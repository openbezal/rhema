//! The real thing over OMT: the desk presents a verse, and a receiver on this machine sees it, then
//! the Clear; quitting ends the feed and OMT itself. Sends only a clearly named test source.
//! `cargo test -p rhema-app omt_e2e -- --ignored --nocapture`

use rhema_omt::{OmtError, Receiver, Sender, loader};
use rhema_output::metadata_attr;

use super::*;

fn runtime() -> rhema_omt::LoadOptions {
    let repo = || std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/omt/macos/libomt.dylib");
    rhema_omt::LoadOptions { explicit: Some(std::env::var_os("RHEMA_OMT_RUNTIME").map_or_else(repo, Into::into)), ..rhema_omt::LoadOptions::default() }
}

const SOURCE: &str = "Rhema App Test OMT (safe to ignore)";

#[test]
#[ignore = "needs the OMT runtime and a network stack; run explicitly"]
fn a_verse_and_its_clear_reach_a_real_omt_receiver_and_quitting_ends_it() {
    let rt = loader::load(&runtime()).expect("OMT runtime");
    // The library adds the computer's name; ask it for the full one.
    let address = Sender::create(rt, SOURCE).unwrap().address();
    let feed = OutputSpec { see_through: true, kind: OutputKind::Omt, ..ndi(1, SOURCE, theme::LOWER_THIRDS) };
    let mut d = desk_with(with(vec![feed]), false);
    d.on_air();
    assert_eq!(d.state(1), OutputState::Live);
    let mut rx = Receiver::connect(rt, &address).unwrap();
    let mut words_at = |rev: u64| {
        let end = Instant::now() + LONG;
        loop {
            assert!(Instant::now() < end, "revision {rev} never arrived");
            let Some(f) = rx.next_frame(Duration::from_millis(200)) else { continue };
            if metadata_attr(&f.metadata, "present").and_then(|r| r.parse().ok()) == Some(rev) {
                return f.bgra.as_chunks::<4>().0.iter().any(|p| p[3] > 8);
            }
        }
    };
    d.act(Action::PresentPassage(john(16)));
    assert!(words_at(d.rev()), "the verse is there");
    d.until("the desk sees the receiver", |d| d.rt.state.outputs.status_line(OutputId(1)) == "Sending · 1 receiver");
    d.act(Action::Clear);
    assert!(!words_at(d.rev()), "the lower thirds are see-through again");

    drop(rx);
    d.rt.state.outputs.control.as_mut().unwrap().close();
    assert_eq!(Sender::create(rt, SOURCE).unwrap_err(), OmtError::ShutDown);
}
