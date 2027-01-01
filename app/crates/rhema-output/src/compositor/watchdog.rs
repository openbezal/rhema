//! Watches the compositor. If it is stuck or gone, Clear and Black are pushed to every output
//! from here, and drawing is restarted on a new thread.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use rhema_program::ProgramScene;

use super::health::Problem;
use super::mailbox::{Desired, Watch};
use super::{Shared, picture, spawn};
use crate::frame::{LookId, Motion};

/// How long to wait before stepping in.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// A Clear or Black that has not been drawn by then is pushed from the watchdog.
    pub clear: Duration,
    /// The operator is told that drawing is stuck.
    pub report: Duration,
    /// Drawing is restarted on a new thread.
    pub restart: Duration,
    /// The same for drawing that has no graphics device ready yet. Getting one ready takes many
    /// seconds on a slow computer, and a restart would only begin it again.
    pub first: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { clear: Duration::from_millis(250), report: Duration::from_secs(2), restart: Duration::from_secs(8), first: Duration::from_secs(45) }
    }
}

/// Restarts allowed close together before giving up until the operator asks again.
const MAX_RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(60);

enum Act {
    Stop,
    PushClear(Box<Desired>),
    Report,
    Restart,
}

pub(super) fn run(shared: Arc<Shared>, limits: Limits) {
    // The change whose wordless picture was already pushed from here.
    let mut pushed = u64::MAX;
    let mut reported: Option<Instant> = None;
    let mut restarts: Vec<Instant> = Vec::new();
    loop {
        let act = shared.mail.watch(|g| {
            if g.stop {
                return Watch::Act(Act::Stop);
            }
            let now = Instant::now();
            let given_up = shared.has_given_up();
            if !given_up && restarts.len() > MAX_RESTARTS {
                restarts.clear(); // the operator pressed "Try again"
            }
            if g.dead && !given_up {
                return Watch::Act(Act::Restart);
            }
            // Late when it has not been drawn at all, or when its fade should have been over.
            let late_at = if g.done != g.seq { Some(g.changed_at) } else { g.fading }.map(|t| t + limits.clear);
            let unpushed = late_at.filter(|_| g.want.is_text_free() && pushed != g.seq);
            if given_up {
                return if unpushed.is_some() { Watch::Act(Act::PushClear(Box::new(g.want.clone()))) } else { Watch::Wait(None) };
            }
            let Some(since) = g.busy_since else {
                reported = None;
                return Watch::Wait(None);
            };
            if unpushed.is_some_and(|t| now >= t) {
                return Watch::Act(Act::PushClear(Box::new(g.want.clone())));
            }
            if reported != Some(since) && now >= since + limits.report {
                reported = Some(since);
                return Watch::Act(Act::Report);
            }
            let restart = if g.warm { limits.restart } else { limits.first };
            if now >= since + restart {
                return Watch::Act(Act::Restart);
            }
            let mut next = since + if reported == Some(since) { restart } else { limits.report };
            if let Some(t) = unpushed {
                next = next.min(t);
            }
            Watch::Wait(Some(next))
        });
        match act {
            Act::Stop => return,
            Act::PushClear(want) => {
                push_clear(&shared, &want);
                // Then have the compositor draw everything again: it may believe an output still
                // shows what it drew before.
                pushed = shared.mail.with(|g| {
                    g.force = true;
                    g.seq += 1;
                    // The watchdog's own push is not a newer state.
                    if g.want.trace == want.trace && Arc::ptr_eq(&g.want.state, &want.state) { g.seq } else { pushed }
                });
            }
            Act::Report => shared.set_problem(Some(Problem::NotResponding)),
            Act::Restart => {
                let now = Instant::now();
                restarts.retain(|t| now - *t < RESTART_WINDOW);
                restarts.push(now);
                let give_up = restarts.len() > MAX_RESTARTS;
                if give_up {
                    shared.set_problem(Some(Problem::Stopped));
                }
                let epoch = shared.mail.with(|g| {
                    g.epoch += 1;
                    g.dead = false;
                    g.warm = false;
                    g.busy_since = None;
                    g.force = true;
                    g.epoch
                });
                shared.stats.recoveries.fetch_add(1, Relaxed);
                if !give_up && spawn(&shared, epoch).is_err() {
                    shared.set_problem(Some(Problem::Stopped));
                }
            }
        }
        shared.changed();
    }
}

fn push_clear(shared: &Shared, want: &Desired) {
    for key in want.looks() {
        let theme = want.themes.get(&key.theme).cloned().unwrap_or_else(|| shared.safe.clone());
        let scene = ProgramScene::derive(&key.state(&want.state), &theme, &key.spec(), None, 0);
        if scene.text.is_some() {
            continue;
        }
        let rev = shared.mail.watchdog_rev();
        let colour = picture::nearest_colour(&scene);
        let px = if key.stamp {
            picture::finish(picture::fill(key.width, key.height, colour, Some(rev as u16)), want.fade, key.alpha)
        } else {
            picture::flat(key.width, key.height, colour, want.fade, key.alpha)
        };
        let frame = shared.frame(want, &key, LookId(0), rev, (0, 1), px, Instant::now(), Motion::None);
        for b in want.bindings.iter().filter(|b| b.look == key) {
            b.sink.submit(frame.clone());
        }
    }
}
