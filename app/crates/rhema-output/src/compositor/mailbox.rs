//! The compositor's mailbox (ARCH §7 primitive (a)): the latest wanted state of the program,
//! swapped under a mutex. Newer values overwrite older ones, so nothing is ever queued, dropped
//! or waited for: a Clear is always the state the compositor sees next.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use rhema_core::{LiveContent, OutputId, PresentRev, ProgramState};
use rhema_program::Theme;

use super::{LookKey, PartLook, initial_state};
use crate::sink::Sink;

/// A sink attached to a Look.
#[derive(Clone)]
pub(crate) struct Binding {
    pub id: OutputId,
    pub look: LookKey,
    pub sink: Arc<dyn Sink>,
}

/// A failure to act out at the next GPU draw (tests only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum Fault {
    Error,
    Panic,
    LoseGpu,
    Stall(Duration),
}

/// What the program should show, as last told by the app.
#[derive(Clone)]
pub(crate) struct Desired {
    pub state: Arc<ProgramState>,
    pub trace: u64,
    pub accepted_at: Instant,
    pub epoch_ms: u64,
    pub page: (PresentRev, usize),
    pub fade: u16,
    pub themes: Arc<HashMap<String, Arc<Theme>>>,
    /// Images, and the first pictures of videos, by asset id.
    pub images: Arc<HashMap<String, rune::Pixels>>,
    /// Where the videos are, by asset id.
    pub videos: Arc<HashMap<String, PathBuf>>,
    pub bindings: Vec<Binding>,
    /// The operator can see the monitors now.
    pub watched: bool,
    /// Outputs to count parts for without drawing them.
    pub count: Vec<(OutputId, PartLook)>,
}

impl Desired {
    /// Whether no output shows words: Clear, Black, or off air.
    pub fn is_text_free(&self) -> bool {
        self.state.black || !self.state.on_air || matches!(self.state.live.content, LiveContent::Cleared(_))
    }
    pub fn looks(&self) -> Vec<LookKey> {
        let mut keys: Vec<LookKey> = Vec::new();
        for b in &self.bindings {
            if !keys.contains(&b.look) {
                keys.push(b.look.clone());
            }
        }
        keys
    }
}

pub(crate) struct Inner {
    pub want: Desired,
    /// Bumped by every change.
    pub seq: u64,
    /// Bumped when a video has a new picture. Not a change to what is wanted: nobody waits for
    /// it, and it never makes a picture of the words late.
    pub tick: u64,
    pub changed_at: Instant,
    /// The last change the compositor finished with.
    pub done: u64,
    /// Draw every Look again, even an unchanged one.
    pub force: bool,
    /// The compositor thread allowed to draw; an abandoned thread has an older one.
    pub epoch: u64,
    /// When the running compositor last made progress; `None` while it waits for work.
    pub busy_since: Option<Instant>,
    /// The compositor thread ended without being asked to.
    pub dead: bool,
    /// Drawing threads alive, including abandoned ones.
    pub threads: usize,
    pub stop: bool,
    rev: u64,
    faults: VecDeque<Fault>,
}

pub(crate) struct Mailbox {
    inner: Mutex<Inner>,
    cv: Condvar,
}

/// One turn of work for the compositor.
pub(crate) struct Job {
    pub want: Desired,
    pub seq: u64,
    pub force: bool,
    pub tick: u64,
    /// Nothing but a video has moved.
    pub only_video: bool,
}

impl Mailbox {
    pub fn new(themes: Vec<Arc<Theme>>) -> Self {
        let want = Desired {
            state: Arc::new(initial_state()),
            trace: 0,
            accepted_at: Instant::now(),
            epoch_ms: 0,
            page: (PresentRev(0), 0),
            fade: 1000,
            themes: Arc::new(themes.into_iter().map(|t| (t.id.clone(), t)).collect()),
            images: Arc::default(),
            videos: Arc::default(),
            bindings: Vec::new(),
            watched: true,
            count: Vec::new(),
        };
        let inner = Inner { want, seq: 0, tick: 0, changed_at: Instant::now(), done: 0, force: false, epoch: 0, busy_since: None, dead: false, threads: 0, stop: false, rev: 0, faults: VecDeque::new() };
        Mailbox { inner: Mutex::new(inner), cv: Condvar::new() }
    }

    /// Change what is wanted and wake the compositor. Never waits for a render.
    pub fn change(&self, f: impl FnOnce(&mut Desired)) {
        self.with(|g| {
            f(&mut g.want);
            g.seq += 1;
            g.changed_at = Instant::now();
        });
    }

    /// What is wanted now.
    pub fn latest(&self) -> Desired {
        self.inner.lock().want.clone()
    }

    /// Run `f` under the lock, then wake every waiter.
    pub fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let r = f(&mut self.inner.lock());
        self.cv.notify_all();
        r
    }

    /// A video has a new picture.
    pub fn tick(&self) {
        self.with(|g| g.tick += 1);
    }

    /// Wait for something to change since `seen` (a change and a tick). `None` = stop (or this thread was replaced).
    /// With `retry`, hand out the same work again after that long even if nothing changed.
    pub fn take(&self, epoch: u64, seen: (u64, u64), retry: Option<Duration>) -> Option<Job> {
        let again = retry.map(|d| Instant::now() + d);
        let mut g = self.inner.lock();
        loop {
            if g.stop || g.epoch != epoch {
                return None;
            }
            let changed = g.seq != seen.0 || g.force || again.is_some_and(|t| Instant::now() >= t);
            if changed || g.tick != seen.1 {
                g.busy_since = Some(Instant::now());
                let job = Job { want: g.want.clone(), seq: g.seq, force: std::mem::take(&mut g.force), tick: g.tick, only_video: !changed };
                drop(g);
                self.cv.notify_all(); // the watchdog times this turn
                return Some(job);
            }
            match again {
                Some(t) => {
                    self.cv.wait_until(&mut g, t);
                }
                None => self.cv.wait(&mut g),
            }
        }
    }

    /// A revision for a frame about to be drawn. It is taken *before* drawing, so a Clear pushed
    /// meanwhile by the watchdog always beats the slower, older picture. `None` if this
    /// compositor thread has been replaced.
    pub fn next_rev(&self, epoch: u64) -> Option<u64> {
        let mut g = self.inner.lock();
        if g.epoch != epoch {
            return None;
        }
        g.rev += 1;
        if g.busy_since.is_some() {
            g.busy_since = Some(Instant::now());
        }
        let rev = g.rev;
        drop(g);
        self.cv.notify_all();
        Some(rev)
    }

    pub fn watchdog_rev(&self) -> u64 {
        let mut g = self.inner.lock();
        g.rev += 1;
        g.rev
    }

    pub fn is_current(&self, epoch: u64) -> bool {
        self.inner.lock().epoch == epoch
    }

    /// Whether nothing newer than `seq` is waiting.
    pub fn is_latest(&self, seq: u64) -> bool {
        self.inner.lock().seq == seq
    }

    /// Whether the turn for `seq` should stop early: a newer Clear or Black is waiting.
    pub fn clear_is_waiting(&self, seq: u64) -> bool {
        let g = self.inner.lock();
        g.seq != seq && g.want.is_text_free()
    }

    pub fn finish(&self, epoch: u64, seq: u64) {
        self.with(|g| {
            if g.epoch == epoch {
                g.done = seq;
                g.busy_since = None;
            }
        });
    }

    /// Wait until everything asked for so far has been handled.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        let mut g = self.inner.lock();
        while g.done != g.seq || g.force {
            if self.cv.wait_until(&mut g, end).timed_out() {
                return g.done == g.seq && !g.force;
            }
        }
        true
    }

    /// For the watchdog: run `f` until it returns a value, sleeping until the next change or
    /// the deadline it asks for.
    pub fn watch<R>(&self, mut f: impl FnMut(&mut Inner) -> Watch<R>) -> R {
        let mut g = self.inner.lock();
        loop {
            match f(&mut g) {
                Watch::Act(r) => return r,
                Watch::Wait(None) => self.cv.wait(&mut g),
                Watch::Wait(Some(t)) => {
                    self.cv.wait_until(&mut g, t);
                }
            }
        }
    }

    pub fn inject(&self, fault: Fault) {
        self.inner.lock().faults.push_back(fault);
    }
    pub fn pop_fault(&self) -> Option<Fault> {
        self.inner.lock().faults.pop_front()
    }
}

/// What the watchdog wants to do after looking at the mailbox.
pub(crate) enum Watch<R> {
    Act(R),
    Wait(Option<Instant>),
}
