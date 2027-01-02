use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use super::*;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The test files draw a white bar that grows from the left: its length in pixels.
fn bar(p: &Picture) -> usize {
    let row = p.height as usize / 2 * p.width as usize * 4;
    p.rgba[row..row + p.width as usize * 4].as_chunks::<4>().0.iter().filter(|q| q[0] > 128).count()
}

fn decoder(name: &str) -> Box<dyn Decoder> {
    open(&fixture(name), LARGEST, &clip::SharedGpu::default()).unwrap()
}

#[test]
fn a_video_plays_every_frame_and_goes_round_again() {
    for name in ["bar.mp4", "bar-with-sound.mov"] {
        let mut d = decoder(name);
        let first = d.next(0.0).unwrap().unwrap();
        assert_eq!((first.width, first.height), (320, 180), "{name}");
        let dt = d.wait(1.0 / 30.0);
        assert!((dt - 1.0 / 30.0).abs() < 1e-3);
        for i in 0..150 {
            let p = if i == 0 { first.clone() } else { d.next(dt).unwrap().unwrap() };
            // Exactly on a frame's edge, rounding may give the one before.
            let at = |i: usize| bar(&p).abs_diff((i % 60 + 1) * 5) <= 2;
            assert!(at(i) || at(i + 59), "{name}: picture {i} is at {}", bar(&p));
        }
    }
}

#[test]
fn a_gif_plays_every_frame_and_goes_round_again() {
    let mut d = decoder("bar.gif");
    let mut seen = vec![bar(&d.next(0.0).unwrap().unwrap())];
    assert!(d.next(0.04).unwrap().is_none(), "the same picture is not sent twice");
    assert!((d.wait(0.0) - 0.06).abs() < 1e-6);
    for _ in 0..41 {
        seen.push(bar(&d.next(d.wait(0.0)).unwrap().unwrap()));
    }
    assert!(seen[..20].is_sorted_by(|a, b| a < b), "{seen:?}");
    assert_eq!(seen[..20], seen[20..40]);
}

#[test]
fn files_that_cannot_be_played_say_so() {
    let dir = std::env::temp_dir().join(format!("rhema-video-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let whole = std::fs::read(fixture("bar.mp4")).unwrap();
    for (name, bytes) in [("words.mp4", b"not a video at all".to_vec()), ("empty.mov", vec![]), ("cut.mp4", whole[..whole.len() / 2].to_vec()), ("cut.gif", b"GIF89a".to_vec())] {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        assert!(first_picture(&path, LARGEST).is_err(), "{name}");
    }
    assert!(first_picture(&dir.join("nothing.mp4"), LARGEST).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// Counts up, one picture every 10 ms, or does as told.
struct Fake(u64, fn(u64) -> Result<(), String>);
impl Decoder for Fake {
    fn next(&mut self, dt: f64) -> Result<Option<Picture>, String> {
        self.0 += (dt * 100.0).round() as u64;
        (self.1)(self.0)?;
        Ok(Some(Picture { width: 1, height: 1, rgba: Arc::from(vec![self.0 as u8; 4]) }))
    }
    fn wait(&self, at_least: f64) -> f64 {
        at_least.max(0.01)
    }
}

fn fakes(opened: &Arc<AtomicUsize>, act: fn(u64) -> Result<(), String>) -> Videos {
    let opened = opened.clone();
    Videos::with(Arc::new(move |_| {
        opened.fetch_add(1, Relaxed);
        Ok(Box::new(Fake(0, act)))
    }))
}

#[track_caller]
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

const GAP: Duration = Duration::from_millis(10);

#[test]
fn a_file_is_decoded_once_and_only_while_someone_is_showing_it() {
    let opened = Arc::new(AtomicUsize::new(0));
    let v = fakes(&opened, |_| Ok(()));
    let (a, b) = (v.viewer(|| {}), v.viewer(|| {}));
    let file = Path::new("x");
    a.set(GAP, [("x", file, true)]);
    b.set(GAP, [("x", file, true)]);
    until("pictures", || v.decoded() > 5);
    assert_eq!(opened.load(Relaxed), 1);

    // Nobody shows it: it stands still, and goes on from there.
    a.set(GAP, [("x", file, false)]);
    b.set(GAP, []);
    std::thread::sleep(GAP * 3);
    let (count, at) = (v.decoded(), a.picture("x").unwrap().picture.rgba[0]);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(v.decoded(), count);
    a.set(GAP, [("x", file, true)]);
    until("the next picture", || v.decoded() > count);
    let on = a.picture("x").unwrap().picture.rgba[0];
    assert!(on > at && on < at + 8, "from {at} to {on}");
    assert_eq!(opened.load(Relaxed), 1);

    // Nobody has a use for it: closed.
    drop(a);
    until("closed", || v.open_files() == 0);
    assert!(b.picture("x").is_none());
}

#[test]
fn a_failure_is_reported_and_can_be_tried_again() {
    let opened = Arc::new(AtomicUsize::new(0));
    let v = fakes(&opened, |n| if n > 3 { Err("broken".into()) } else { Ok(()) });
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    let a = v.viewer(move || {
        count.fetch_add(1, Relaxed);
    });
    let here = fixture("bar.gif");
    a.set(GAP, [("x", here.as_path(), true)]);
    until("the failure", || a.problem("x") == Some(VideoProblem::Unplayable));
    assert_eq!(opened.load(Relaxed), 1 + REOPENS, "tried again while it had been working");
    assert!(a.picture("x").is_none(), "the fallback colour shows");
    assert!(told.load(Relaxed) > 0);
    v.retry("x");
    until("another try", || opened.load(Relaxed) > 1 + REOPENS);

    a.set(GAP, [("y", Path::new("/nowhere/at/all.mp4"), true)]);
    until("the second failure", || a.problem("y") == Some(VideoProblem::Missing));
}

#[test]
fn a_stuck_decoder_never_gets_a_second_thread() {
    static OPENED: AtomicUsize = AtomicUsize::new(0);
    let v = Videos::with(Arc::new(|_| {
        OPENED.fetch_add(1, Relaxed);
        loop {
            std::thread::park();
        }
    }));
    let a = v.viewer(|| {});
    for _ in 0..20 {
        a.set(GAP, [("x", Path::new("x"), true)]);
        a.set(GAP, []);
    }
    a.set(GAP, [("x", Path::new("x"), true)]);
    until("the report", || a.problem("x") == Some(VideoProblem::Stuck));
    assert_eq!(OPENED.load(Relaxed), 1);
}

#[cfg(unix)]
fn memory_mb() -> f64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap() / 1024.0
}

/// Run by itself (`--ignored`): other tests in this process change its memory.
#[cfg(unix)]
#[test]
#[ignore = "measures the whole process, so it must run alone"]
fn memory_stays_flat_over_many_rounds() {
    for (name, dt, round) in [("bar.mp4", 1.0 / 30.0, 60), ("bar.gif", 0.1, 20)] {
        let mut d = decoder(name);
        let mut rounds = |n: usize| (0..n * round).for_each(|_| drop(d.next(dt).unwrap()));
        rounds(20);
        let before = memory_mb();
        rounds(200);
        let after = memory_mb();
        println!("{name}: {before:.0} MB after 20 rounds, {after:.0} MB after 220");
        assert!(after - before < 25.0, "{name}: {before} to {after} MB");
    }
}
