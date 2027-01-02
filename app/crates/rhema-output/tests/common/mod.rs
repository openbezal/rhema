//! Helpers shared by the output tests.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rhema_core::{ClearMode, Live, LiveContent, LiveVerse, Passage, PassageRef, PresentRev, ProgramState, TranslationCode};
use rhema_output::{AlphaMode, Frame, FrameRate, OutputConfig, OutputKind, VideoOut};

pub fn words(rev: u64, text: &str) -> Arc<ProgramState> {
    let v = PassageRef::new(43, 3, 16).unwrap();
    Arc::new(ProgramState {
        live: Live {
            rev: PresentRev(rev),
            content: LiveContent::Scripture {
                passage: Passage::verse(v),
                book: None,
                primary: TranslationCode::new("KJV").unwrap(),
                secondary: None,
                verses: vec![LiveVerse { verse: v, primary: text.into(), secondary: None }],
            },
            by_operator: true,
        },
        on_air: true,
        black: false,
        desk: rhema_core::Desk::Bible, other: None,
    })
}

pub fn john(rev: u64) -> Arc<ProgramState> {
    words(rev, &format!("For God so loved the world ({rev})."))
}

pub fn cleared(rev: u64, mode: ClearMode) -> Arc<ProgramState> {
    Arc::new(ProgramState { live: Live { rev: PresentRev(rev), content: LiveContent::Cleared(mode), by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None })
}

pub fn black(state: &ProgramState) -> Arc<ProgramState> {
    Arc::new(ProgramState { black: true, ..state.clone() })
}

#[track_caller]
pub fn wait_for<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + timeout;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// When a frame was sent, its pixels, and the present revision it shows.
type SentFrame = (Instant, Arc<Vec<u8>>, u64);

/// Keeps every frame a paced output sends.
#[derive(Clone, Default)]
pub struct Sent(pub Arc<Mutex<Vec<SentFrame>>>);

struct Recorder(Sent, Option<(u64, Arc<Vec<u8>>)>);
impl VideoOut for Recorder {
    fn send(&mut self, f: &Frame) -> Result<(), String> {
        let px = match &self.1 {
            Some((rev, px)) if *rev == f.rev.0 => px.clone(),
            _ => Arc::new(f.pixels.to_vec()),
        };
        self.1 = Some((f.rev.0, px.clone()));
        self.0.0.lock().unwrap().push((Instant::now(), px, f.present_rev.0));
        Ok(())
    }
}

impl Sent {
    pub fn output(&self, theme: &str, alpha: AlphaMode) -> OutputConfig {
        let me = self.clone();
        // Two feeds cannot share a name.
        let name = format!("test {:p}", Arc::as_ptr(&self.0));
        let kind = OutputKind::Paced { name, rate: FrameRate::Fps30, factory: Arc::new(move || Ok(Box::new(Recorder(me.clone(), None)) as Box<dyn VideoOut>)) };
        OutputConfig { kind, theme: theme.into(), ..OutputConfig::tap(320, 180, alpha) }
    }
    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
    pub fn last(&self) -> Option<(Arc<Vec<u8>>, u64)> {
        self.0.lock().unwrap().last().map(|(_, p, r)| (p.clone(), *r))
    }
    /// Whether the last picture sent is one flat colour.
    pub fn is_flat(&self, px: [u8; 4]) -> bool {
        self.last().is_some_and(|(p, _)| p.as_chunks::<4>().0.iter().all(|q| *q == px))
    }
    pub fn has_words(&self) -> bool {
        self.last().is_some_and(|(p, _)| p.as_chunks::<4>().0.iter().any(|q| *q != p[..4]))
    }
}
