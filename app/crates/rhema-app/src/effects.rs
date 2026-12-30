//! The effect runner: executes what `Core::apply` returns. What concerns the picture goes to an
//! [`OutputSink`]; `services::outputs` implements it.

use std::sync::Arc;

use rhema_core::{Core, Effect, Millis, PresentRev, ProgramState};
use rhema_ui::EffectSink;
use rhema_ui::data::DataRequest;
use rhema_ui::outputs::Outputs;
use rhema_ui::themes::ThemesChanged;

use crate::services::listen::Listen;
use crate::services::persist::Persist;
use crate::services::remote::Remote;

/// Where program snapshots go to be composed and sent to every output (04-outputs).
pub trait OutputSink {
    /// `part`: which part of a long verse to begin with, if not the first.
    fn render(&mut self, program: Arc<ProgramState>, part: Option<u16>);
    /// Show another part of what is Live at `rev`.
    fn part(&mut self, rev: PresentRev, part: u16);
    /// Master opacity, in thousandths.
    fn fade(&mut self, thousandths: u16);
    /// The saved themes changed. The outputs redraw what is live once by themselves when a theme
    /// they use has a new revision, so no render follows.
    fn themes(&mut self, _: ThemesChanged) {}
}

/// `None` in tests that show nothing outside the desk.
impl<O: OutputSink> OutputSink for Option<O> {
    fn render(&mut self, program: Arc<ProgramState>, part: Option<u16>) {
        if let Some(o) = self {
            o.render(program, part);
        }
    }
    fn part(&mut self, rev: PresentRev, part: u16) {
        if let Some(o) = self {
            o.part(rev, part);
        }
    }
    fn fade(&mut self, thousandths: u16) {
        if let Some(o) = self {
            o.fade(thousandths);
        }
    }
    fn themes(&mut self, t: ThemesChanged) {
        if let Some(o) = self {
            o.themes(t);
        }
    }
}

pub struct Runner<O: OutputSink> {
    pub output: O,
    /// `None` in tests that do not listen.
    pub listen: Option<Listen>,
    /// Saved settings and the journal; `None` for demos and snapshots.
    pub persist: Option<Persist>,
    pub remote: Option<Remote>,
}

impl<O: OutputSink> EffectSink for Runner<O> {
    fn run(&mut self, effects: Vec<Effect>) {
        // A new verse and the part it begins with go out together, or another part of either verse
        // would be seen for a moment.
        let begins_with = effects.iter().rev().find_map(|e| match e {
            Effect::Page { rev, page } => Some((*rev, *page)),
            _ => None,
        });
        let new = effects.iter().rev().find_map(|e| match e {
            Effect::Render(p) => Some(p.live.rev),
            _ => None,
        });
        for e in effects {
            if let Some(l) = &self.listen {
                l.effect(&e);
            }
            if let Some(p) = &mut self.persist {
                p.effect(&e);
            }
            match e {
                Effect::Render(p) => {
                    let part = begins_with.filter(|b| b.0 == p.live.rev).map(|b| b.1);
                    self.output.render(p, part);
                }
                Effect::Page { rev, page } if new != Some(rev) => self.output.part(rev, page),
                Effect::Fade(f) => self.output.fade(f),
                _ => {}
            }
        }
    }

    fn settled(&mut self, core: &Core, now: Millis) {
        if let Some(p) = &mut self.persist {
            p.settled(core, now);
        }
        if let Some(r) = &self.remote {
            r.publish(core);
        }
    }

    fn data(&mut self, req: DataRequest) {
        if let DataRequest::Remote { settings, save } = &req {
            if let Some(r) = &self.remote {
                r.set(settings.clone());
            }
            if !save {
                return;
            }
        }
        if let Some(p) = &mut self.persist {
            let remote = &self.remote;
            p.request(req, || {
                let status = remote.as_ref().map(|r| serde_json::to_value(&*r.status()));
                status.and_then(Result::ok).unwrap_or_default()
            });
        }
    }

    fn closing(&mut self) {
        if let Some(p) = &mut self.persist {
            p.close();
        }
    }

    fn outputs_changed(&mut self, core: &Core, outputs: &Outputs) {
        if let Some(r) = &mut self.remote {
            r.outputs(core, outputs);
        }
    }

    fn themes_changed(&mut self, t: ThemesChanged) {
        self.output.themes(t);
    }
}
