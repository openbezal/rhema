//! The updater opens a version it just fetched once, before anyone asked for it.

use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn a_version_being_made_ready_never_opens_a_window() {
    let folder = std::env::temp_dir().join(format!("rhema-warm-{}", std::process::id()));
    let mut child = Command::new(env!("CARGO_BIN_EXE_rhema"))
        .arg("--stage-warm")
        .env("RUNE_DIRS_ROOT", &folder)
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    let ended = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > until {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(ended.is_some_and(|s| s.success()), "it must close by itself");
    assert!(!folder.exists(), "and leave nothing behind");
}
