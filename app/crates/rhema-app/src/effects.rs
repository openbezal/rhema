//! The effect runner: executes what `Core::apply` returns. Program frames go to an
//! [`OutputSink`]; `rhema-output`'s compositor implements it when it lands.

use std::sync::Arc;

use rhema_core::{Effect, ProgramState};
use rhema_ui::EffectSink;

/// Where program snapshots go to be composed and sent to every output (04-outputs).
pub trait OutputSink {
    fn render(&mut self, program: Arc<ProgramState>);
}

/// Stand-in sink: keeps the latest program and counts renders.
#[derive(Default)]
pub struct StubSink {
    pub renders: u64,
    pub latest: Option<Arc<ProgramState>>,
}

impl OutputSink for StubSink {
    fn render(&mut self, program: Arc<ProgramState>) {
        self.renders += 1;
        self.latest = Some(program);
    }
}

pub struct Runner<O: OutputSink> {
    pub output: O,
}

impl<O: OutputSink> EffectSink for Runner<O> {
    fn run(&mut self, effects: Vec<Effect>) {
        for e in effects {
            // Services (STT, detector, journal, themes) are not wired into the app yet.
            if let Effect::Render(p) = e {
                self.output.render(p);
            }
        }
    }
}
