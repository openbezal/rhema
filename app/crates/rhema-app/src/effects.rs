//! The effect runner: executes what `Core::apply` returns. Program frames go to an
//! [`OutputSink`]; `rhema-output`'s compositor implements it when it lands.

use std::sync::Arc;

use rhema_core::{Core, Effect, Millis, ProgramState};
use rhema_ui::EffectSink;
use rhema_ui::data::DataRequest;
use rhema_ui::settings::KeyRequest;

use crate::services::keys::Keyring;
use crate::services::persist::Persist;
use crate::services::remote::Remote;

use crate::services::listen::Listen;
use rhema_ui::themes::ThemesChanged;

/// Where program snapshots go to be composed and sent to every output (04-outputs).
pub trait OutputSink {
    fn render(&mut self, program: Arc<ProgramState>);
    /// The saved themes changed. The outputs redraw what is live once by themselves when a theme
    /// they use has a new revision, so no render follows.
    fn themes(&mut self, _: ThemesChanged) {}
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
    /// `None` in tests that do not listen.
    pub listen: Option<Listen>,
    /// Saved settings and the journal; `None` for demos and snapshots.
    pub persist: Option<Persist>,
    pub remote: Option<Remote>,
    /// Looks after the Deepgram key.
    pub keys: Option<Keyring>,
}

impl<O: OutputSink> EffectSink for Runner<O> {
    fn run(&mut self, effects: Vec<Effect>) {
        for e in effects {
            if let Some(l) = &self.listen {
                l.effect(&e);
            }
            if let Some(p) = &mut self.persist {
                p.effect(&e);
            }
            if let Effect::Render(p) = e {
                self.output.render(p);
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
        match &req {
            DataRequest::Options { options, .. } => {
                if let Some(l) = &self.listen {
                    l.set_mic(options.mic.clone());
                }
            }
            DataRequest::NewRemoteCode => {
                if let Some(r) = &self.remote {
                    r.new_code();
                }
                return;
            }
            DataRequest::Key(k) => return self.key(k),
            DataRequest::Microphones => return self.listen.iter().for_each(Listen::microphones),
            DataRequest::TestMicrophone(on) => return self.listen.iter().for_each(|l| l.test(*on)),
            _ => {}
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

    fn themes_changed(&mut self, t: ThemesChanged) {
        if let Some(p) = &self.persist {
            p.themes();
        }
        self.output.themes(t);
    }
}

impl<O: OutputSink> Runner<O> {
    fn key(&self, k: &KeyRequest) {
        match (k, &self.listen, &self.keys) {
            (KeyRequest::Check, Some(l), _) => l.check_key(),
            (k, _, Some(keys)) => keys.ask(k.clone()),
            _ => {}
        }
    }
}
