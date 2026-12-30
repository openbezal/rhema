//! Spike S1: can a headless Rune renderer run on a background thread, at 1080p, while the
//! operator window stays responsive? Prints per-frame timings and writes one frame to disk.
//! `cargo run --release` (with window) or `cargo run --release -- --no-window`.

use std::time::Instant;

use rune::tooling::{HeadlessStepper, HeadlessStepperConfig};
use rune::tok::TextStyle;
use rune::{App, AppSpec, Color, Cx, El, col, el, text};

const VERSES: [(&str, &str); 4] = [
    ("John 3:16 · NKJV", "For God so loved the world that He gave His only begotten Son, that whoever believes in Him should not perish but have everlasting life."),
    ("Genesis 1:9 · NKJV", "Then God said, \"Let the waters under the heavens be gathered together into one place, and let the dry land appear\"; and it was so."),
    ("Psalm 23:1 · NKJV", "The LORD is my shepherd; I shall not want."),
    ("Romans 8:28 · NKJV", "And we know that all things work together for good to those who love God, to those who are the called according to His purpose."),
];

#[derive(Default)]
struct Output { verse: usize, keyed: bool }

fn output_view(s: &Output, _: &mut Cx<Output>) -> El {
    let (r, body) = VERSES[s.verse % VERSES.len()];
    let card = col().gap(18.0).padding(48.0).radius(16.0).fill(Color::srgba(0x0a0810c8))
        .child(text(r).font(TextStyle::new(30.0, 500.0)).color(Color::srgb(0xc8d2ff)))
        .child(text(body).font(TextStyle::new(56.0, 400.0)).wrap().color(Color::WHITE));
    let root = col().w_full().h_full().padding(96.0);
    let root = if s.keyed { root } else { root.fill(Color::srgb(0x121014)) };
    root.child(el().grow(1.0)).child(card)
}

#[derive(Default)]
struct Desk { status: String, clicks: u32 }

fn desk_view(s: &Desk, _: &mut Cx<Desk>) -> El {
    col().w_full().h_full().center().gap(16.0).fill(Color::srgb(0x121014))
        .child(text(format!("Compositor: {}", s.status)).font(TextStyle::new(18.0, 500.0)).color(Color::WHITE))
        .child(el().key("btn").padding(12.0).radius(8.0).fill(Color::srgb(0x7aa2ff))
            .on_press(|s: &mut Desk| s.clicks += 1)
            .child(text(format!("UI still responsive · clicks {}", s.clicks)).color(Color::BLACK)))
}

struct Stats { label: &'static str, ms: Vec<f64> }
impl Stats {
    fn report(&mut self) -> String {
        self.ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| self.ms[((self.ms.len() as f64 - 1.0) * q) as usize];
        format!("{:<26} n={:<4} p50={:6.2}ms p95={:6.2}ms max={:6.2}ms", self.label, self.ms.len(), p(0.5), p(0.95), p(1.0))
    }
}

fn compositor(transparent: bool) -> Result<Vec<String>, String> {
    let thread = std::thread::current().name().unwrap_or("?").to_string();
    let t0 = Instant::now();
    let app = App::new_with(AppSpec::new("output", (1920.0, 1080.0), Output::default, output_view), move || Output { verse: 0, keyed: transparent });
    let mut st = HeadlessStepper::new(app, HeadlessStepperConfig::default().size(1920.0, 1080.0).scale(1.0).fps(60.0).transparent(transparent))?;
    let init = t0.elapsed().as_secs_f64() * 1e3;
    let (mut change, mut steady) = (Stats { label: "verse change (step+read)", ms: vec![] }, Stats { label: "unchanged (step+read)", ms: vec![] });
    let mut first = None;
    for i in 0..400 {
        let changed = i % 10 == 0;
        if changed { st.update(|s, _| s.verse += 1); }
        let t = Instant::now();
        let (frame, _) = st.step_and_read_rgba()?;
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if i < 5 { continue; } // warm-up: shader + glyph caches
        if changed { change.ms.push(ms) } else { steady.ms.push(ms) }
        if first.is_none() && i >= 10 { first = Some(frame); }
    }
    let f = first.unwrap();
    let name = if transparent { "s1-frame-transparent.ppm" } else { "s1-frame.ppm" };
    let mut out = format!("P6\n{} {}\n255\n", f.width, f.height).into_bytes();
    for px in f.bytes.chunks_exact(4) { out.extend_from_slice(&px[..3]); }
    std::fs::write(name, out).map_err(|e| e.to_string())?;
    let alpha_min = f.bytes.chunks_exact(4).map(|p| p[3]).min().unwrap();
    let corner = &f.bytes[..4]; let mid = { let i = ((f.height as usize - 200) * f.width as usize + 300) * 4; &f.bytes[i..i + 4] };
    Ok(vec![
        format!("thread={thread} transparent={transparent} size={}x{} init={init:.0}ms alpha_min={alpha_min} corner={corner:?} card={mid:?}", f.width, f.height),
        change.report(), steady.report(),
    ])
}

fn run_both() -> Vec<String> {
    let mut lines = vec![];
    for t in [false, true] {
        match compositor(t) { Ok(l) => lines.extend(l), Err(e) => lines.push(format!("ERROR transparent={t}: {e}")) }
    }
    lines
}

fn main() {
    if std::env::args().any(|a| a == "--no-window") {
        let h = std::thread::Builder::new().name("compositor".into()).spawn(run_both).unwrap();
        for l in h.join().unwrap() { println!("{l}"); }
        return;
    }
    let app = App::new(AppSpec::new("S1 operator", (520.0, 200.0), || Desk { status: "rendering…".into(), clicks: 0 }, desk_view));
    let handle = app.handle();
    std::thread::Builder::new().name("compositor".into()).spawn(move || {
        let lines = run_both();
        for l in &lines { println!("{l}"); }
        let quit = std::env::args().any(|a| a == "--quit");
        handle.update(move |s, tx| { s.status = "done (see terminal)".into(); if quit { tx.quit(); } });
    }).unwrap();
    app.run();
}
