//! Rendering must never start Rune's shader cache saves, which crash inside Metal when several
//! devices save at once (see `avoid_shader_cache_crash`).
#![cfg(target_os = "macos")]

use std::process::Command;
use std::sync::Arc;

use rhema_core::{ClearMode, Live, LiveContent, PresentRev, ProgramState};
use rhema_program::{LookSpec, ProgramScene, RuneMeasurer, Stage, Theme};

const CHILD: &str = "RHEMA_TEST_CACHE_CHILD";

#[test]
fn many_devices_never_save_a_shader_cache() {
    if std::env::var_os(CHILD).is_some() {
        return render_on_many_devices();
    }
    // The folder is chosen by environment variable, so render in a child process.
    let dir = std::env::temp_dir().join(format!("rhema-shader-cache-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ran = Command::new(std::env::current_exe().unwrap())
        .arg("many_devices_never_save_a_shader_cache")
        .env(CHILD, "1")
        .env("RUNE_PIPELINE_CACHE_DIR", &dir)
        .env_remove("RUNE_PIPELINE_CACHE")
        .status()
        .unwrap();
    let saved: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ran.success(), "{ran}");
    assert!(saved.is_empty(), "saved {saved:?}");
}

fn render_on_many_devices() {
    let threads: Vec<_> = (0..6)
        .map(|_| {
            std::thread::spawn(|| {
                let live = Live { rev: PresentRev(1), content: LiveContent::Cleared(ClearMode::Background), by_operator: true };
                let state = ProgramState { live, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
                let started = std::time::Instant::now();
                let mut stage = Stage::new(320, 180, None).unwrap();
                let scene = ProgramScene::compose(&state, &Arc::new(Theme::classic_dark()), &LookSpec::opaque(320, 180), 0, &RuneMeasurer);
                stage.render(Arc::new(scene)).unwrap();
                println!("first picture after {:?}", started.elapsed());
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    std::thread::sleep(std::time::Duration::from_secs(1)); // a save would run in the background
}
