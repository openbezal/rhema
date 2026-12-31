//! Fades (OUT-13): from the pixels an output has now to the picture it would have been cut to.
//!
//! Pictures are mixed on the CPU, as the output is given them, so a still theme needs no drawing
//! for a fade, one to Black or a plain Clear needs no graphics device, and the last picture is
//! the cut one, byte for byte. Where both sides show the same video, only the words over it are
//! mixed, so that it plays on.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rhema_ndi::AlphaMode;
use rhema_program::{ProgramScene, Transition};

use super::mailbox::Desired;
use super::{Compositor, DrawError, LookKey, Problem, Shown, picture};
use crate::frame::Motion;

/// The weight of a picture that has arrived.
pub(super) const FULL: u16 = 256;

/// One Look's fade.
pub(super) struct Fade {
    /// The pixels that were on screen.
    from: Arc<[u8]>,
    /// The picture it ends with. `None` once the video in it has moved on.
    to: Option<Arc<[u8]>>,
    start: Instant,
    length: Duration,
    gap: Duration,
    /// When its next picture is due.
    pub next: Instant,
    pub over: Option<OverVideo>,
}

/// The words of both sides, premultiplied, for the video both show.
pub(super) struct OverVideo {
    from: Words,
    to: Option<Vec<u8>>,
    /// The words as last mixed: where the next fade starts.
    now: Option<Vec<u8>>,
    /// What is behind them, and which picture of the video that is.
    behind: Option<(u64, Vec<u8>)>,
}

enum Words {
    Scene(Box<ProgramScene>),
    Pixels(Vec<u8>),
}

impl Fade {
    /// A fade from what `old` has on screen to `to`, if the theme asks for one and there is
    /// anything to see. Words count from when they are drawn, so none of the fade is lost to
    /// that. Clear and Black count from `pressed`: they are over in time whatever came between.
    pub fn begin(old: &mut Shown, scene: &ProgramScene, to: &Arc<[u8]>, pressed: Instant, gap: Duration) -> Option<Fade> {
        let Transition::Fade { ms } = scene.theme.transition else { return None };
        let from = &old.frame.pixels;
        if from.len() != to.len() || from == to {
            return None;
        }
        let over = if !old.scene.shares_video(scene) {
            None
        } else {
            match &mut old.fade {
                None if old.problem.is_some() => None,
                None => Some(Words::Scene(Box::new(old.scene.clone()))),
                // Caught on the way between two sets of words, or over something else as well:
                // then that picture stands still while it goes.
                Some(f) => f.over.as_mut().and_then(|o| o.now.take()).map(Words::Pixels),
            }
        };
        let now = Instant::now();
        let f = Fade {
            from: from.clone(),
            to: Some(to.clone()),
            start: if scene.text.is_some() { now } else { pressed },
            length: Duration::from_millis(ms.into()),
            gap,
            next: now + gap,
            over: over.map(|from| OverVideo { from, to: None, now: None, behind: None }),
        };
        (f.weight(now) < FULL).then_some(f)
    }

    /// How much of the new picture shows at `now`, of [`FULL`]. One step ahead, so the first
    /// picture already shows it and the last is out before the time is up.
    pub fn weight(&self, now: Instant) -> u16 {
        let at = (now.saturating_duration_since(self.start) + self.gap).as_secs_f32() / self.length.as_secs_f32().max(0.001);
        ((at * f32::from(FULL)) as u16).clamp(1, FULL)
    }

    pub fn ends(&self) -> Instant {
        self.start + self.length
    }

    /// Plan the picture after the one made at `now`.
    pub fn advance(&mut self, now: Instant) {
        self.next = (self.next + self.gap).max(now);
    }

    /// The same fade, to a newer picture of the same thing.
    pub fn with(self, to: Arc<[u8]>) -> Fade {
        Fade { to: Some(to), ..self }
    }

    pub fn mixed(&self, to: &[u8], weight: u16, alpha: AlphaMode) -> Arc<[u8]> {
        let mut px = self.from.clone();
        mix(Arc::make_mut(&mut px), to, weight, alpha);
        px
    }
}

impl Compositor {
    /// The next picture of a Look's fade to `scene`. `Err` = this thread has been replaced.
    pub(super) fn step(&mut self, want: &Desired, key: &LookKey, scene: ProgramScene) -> Result<Option<Problem>, ()> {
        let started = Instant::now();
        let Some(rev) = self.next_rev() else { return Err(()) };
        let Some(last) = self.looks.get_mut(key).and_then(|l| l.last.as_mut()) else { return Ok(None) };
        let (problem, moved) = (last.problem, last.scene != scene);
        // Gone when the watchdog has just stepped in: everything is about to be drawn again.
        let Some(mut fade) = last.fade.take() else { return Ok(problem) };
        let weight = fade.weight(started);
        let before = if moved { fade.to.take() } else { None };
        let mut px = None;
        if let Some(to) = &fade.to
            && weight == FULL
        {
            px = Some(to.clone());
        } else if let Some(over) = &mut fade.over
            && weight < FULL
        {
            match self.mix_over_video(key, over, &scene, weight) {
                Ok(p) => px = Some(picture::finish(p, want.fade, key.alpha)),
                Err(DrawError::Replaced) => return Err(()),
                Err(_) => fade.length = Duration::ZERO, // the whole picture, with every way out it has
            }
        } else if let Some(to) = &fade.to {
            px = Some(fade.mixed(to, weight, key.alpha));
        }
        if let Some(px) = px {
            fade.advance(Instant::now());
            let (fade, motion) = if weight < FULL { (Some(fade), Motion::Fade) } else { (None, Motion::None) };
            self.put(want, key, scene, rev, px, started, problem, fade, motion);
            return Ok(problem);
        }
        // Its video has moved, or the fade is over: draw it as it would be without one.
        self.put_back(key, Some(fade));
        let done = self.draw(want, key, scene)?;
        if done == Some(Problem::HoldingLastPicture) {
            // Never stay half way: the picture before, or if there is none, try again.
            self.put_back(key, None);
            match (before, self.next_rev()) {
                (Some(to), Some(rev)) => {
                    let Some(scene) = self.looks.get(key).and_then(|l| l.last.as_ref()).map(|l| l.scene.clone()) else { return Ok(done) };
                    self.put(want, key, scene, rev, to, started, problem, None, Motion::None);
                }
                _ => {
                    if let Some(l) = self.looks.get_mut(key).and_then(|l| l.last.as_mut()) {
                        l.overtaken = true;
                    }
                }
            }
        }
        Ok(done)
    }

    fn put_back(&mut self, key: &LookKey, fade: Option<Fade>) {
        if let Some(l) = self.looks.get_mut(key).and_then(|l| l.last.as_mut()) {
            l.fade = fade;
        }
    }

    /// The words at `weight` over the video as it is in `scene`, straight alpha.
    fn mix_over_video(&mut self, key: &LookKey, over: &mut OverVideo, scene: &ProgramScene, weight: u16) -> Result<Vec<u8>, DrawError> {
        if let Words::Scene(s) = &over.from {
            over.from = Words::Pixels(self.draw_words(key, s)?);
        }
        if over.to.is_none() {
            over.to = Some(self.draw_words(key, scene)?);
        }
        let step = scene.image.as_ref().map_or(0, |i| i.step);
        if over.behind.as_ref().is_none_or(|(s, _)| *s != step) {
            over.behind = Some((step, self.try_draw(key, scene.background_only())?));
        }
        let (Words::Pixels(from), Some(to), Some((_, behind))) = (&over.from, &over.to, &over.behind) else { return Err(DrawError::Failed) };
        let mut words = from.clone();
        mix(&mut words, to, weight, AlphaMode::Premultiplied);
        let px = lay_over(&words, behind);
        over.now = Some(words);
        Ok(px)
    }

    fn draw_words(&mut self, key: &LookKey, scene: &ProgramScene) -> Result<Vec<u8>, DrawError> {
        if scene.text.is_none() {
            return Ok(vec![0; key.width as usize * key.height as usize * 4]);
        }
        let mut px = self.try_draw(key, scene.words_only())?;
        rhema_ndi::alpha::from_straight_in_place(&mut px, AlphaMode::Premultiplied);
        Ok(px)
    }
}

/// `at` and `to` in proportion, in `at`. Colour always counts by how solid it is, so an edge that
/// comes or goes over nothing never darkens; equal pixels stay as they are.
fn mix(at: &mut [u8], to: &[u8], weight: u16, alpha: AlphaMode) {
    if alpha != AlphaMode::Straight {
        return lerp(at, to, weight);
    }
    let w = [u32::from(FULL - weight), u32::from(weight)];
    for (a, b) in at.as_chunks_mut::<64>().0.iter_mut().zip(to.as_chunks::<64>().0) {
        if a == b {
            continue;
        }
        if a.iter().zip(b.iter()).skip(3).step_by(4).all(|(p, q)| p & q == 255) {
            lerp(a, b, weight);
            continue;
        }
        straight(a, b, w);
    }
    let rest = at.len() / 64 * 64;
    straight(&mut at[rest..], &to[rest..], w);
}

fn lerp(at: &mut [u8], to: &[u8], weight: u16) {
    let keep = FULL - weight;
    for (a, b) in at.iter_mut().zip(to) {
        *a = ((u16::from(*a) * keep + u16::from(*b) * weight + 128) >> 8) as u8;
    }
}

fn straight(at: &mut [u8], to: &[u8], w: [u32; 2]) {
    for (a, b) in at.as_chunks_mut::<4>().0.iter_mut().zip(to.as_chunks::<4>().0) {
        let (wa, wb) = (u32::from(a[3]) * w[0], u32::from(b[3]) * w[1]);
        let sum = wa + wb;
        let solid = (sum + 128) >> 8;
        if solid == 0 {
            *a = [0; 4];
            continue;
        }
        for i in 0..3 {
            a[i] = ((u32::from(a[i]) * wa + u32::from(b[i]) * wb + sum / 2) / sum) as u8;
        }
        a[3] = solid as u8;
    }
}

/// Premultiplied `top` over straight-alpha `under`, straight alpha.
fn lay_over(top: &[u8], under: &[u8]) -> Vec<u8> {
    let part = |c: u8, of: u8| {
        let t = u32::from(c) * u32::from(of) + 128;
        ((t + (t >> 8)) >> 8) as u8
    };
    let mut out = under.to_vec();
    for (o, t) in out.as_chunks_mut::<4>().0.iter_mut().zip(top.as_chunks::<4>().0) {
        let show = 255 - t[3];
        if o[3] == 255 {
            for i in 0..3 {
                o[i] = t[i].saturating_add(part(o[i], show));
            }
            continue;
        }
        let solid = t[3].saturating_add(part(o[3], show));
        for i in 0..3 {
            let c = u32::from(t[i].saturating_add(part(part(o[i], o[3]), show)));
            o[i] = if solid == 0 { 0 } else { ((c * 255 + u32::from(solid) / 2) / u32::from(solid)).min(255) as u8 };
        }
        o[3] = solid;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed(a: [u8; 4], b: [u8; 4], weight: u16, alpha: AlphaMode) -> [u8; 4] {
        // Long enough to go through both the quick way and the rest.
        let mut at = a.repeat(17);
        mix(&mut at, &b.repeat(17), weight, alpha);
        assert!(at.as_chunks::<4>().0.iter().all(|p| *p == at[..4]));
        [at[0], at[1], at[2], at[3]]
    }

    #[test]
    fn words_over_nothing_keep_their_colour_and_only_grow_solid() {
        let gold = [255, 212, 121, 255];
        for w in [1, 64, 128, 255] {
            let p = mixed([0; 4], gold, w, AlphaMode::Straight);
            assert_eq!(p[..3], gold[..3], "no dark edge at {w}: {p:?}");
            assert_eq!(u16::from(p[3]), (255 * w + 128) >> 8);
        }
        assert_eq!(mixed([0; 4], gold, 128, AlphaMode::Premultiplied), [128, 106, 61, 128]);
        assert_eq!(mixed(gold, [0; 4], FULL, AlphaMode::Straight), [0; 4]);
        // A see-through box turning into a solid one of another colour, against real numbers.
        let p = mixed([10, 8, 16, 100], [200, 0, 0, 255], 128, AlphaMode::Straight);
        assert_eq!(p, [146, 2, 5, 178]);
    }

    #[test]
    fn what_is_the_same_on_both_sides_never_changes() {
        for alpha in [AlphaMode::None, AlphaMode::Straight, AlphaMode::Premultiplied] {
            for a in 0..=255u8 {
                let px = if alpha == AlphaMode::Straight && a > 0 { [251, 7, 130, a] } else { [a / 2, a, a / 3, a] };
                for w in [1, 77, 128, 255] {
                    assert_eq!(mixed(px, px, w, alpha), px, "{alpha:?} at {w}");
                }
            }
        }
    }

    #[test]
    fn words_lie_over_a_video_as_they_do_over_anything() {
        assert_eq!(lay_over(&[0; 4], &[9, 80, 200, 255]), [9, 80, 200, 255]);
        assert_eq!(lay_over(&[128, 128, 128, 128], &[0, 100, 255, 255]), [128, 178, 255, 255]);
        assert_eq!(lay_over(&[128, 0, 0, 128], &[0, 0, 0, 0]), [255, 0, 0, 128], "nothing behind: the words alone");
        assert_eq!(lay_over(&[0; 4], &[0, 0, 0, 0]), [0; 4]);
    }
}
