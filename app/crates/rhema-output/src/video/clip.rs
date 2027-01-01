//! A video file, decoded by the operating system through Rune: AVFoundation on macOS, Media
//! Foundation on Windows, GStreamer on Linux. Nothing is bundled.
//!
//! The player is drawn on a small headless stage of its own and read back. The stage's clock is
//! moved by hand, which is what makes Rune decode on this thread, in order, with no window. The
//! player is made without sound: no audio device is ever opened.

use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use rune::media::PlayerState;
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig};
use rune::{App, AppSpec, Cx, El, Gpu, Player, SurfaceFit, el};

use super::{Decoder, Picture};

/// Used when a file does not say how many pictures a second it has.
const USUAL_FRAME: f64 = 1.0 / 30.0;

/// One graphics device for all videos, apart from the one the outputs are drawn with, so that
/// trouble here cannot reach them.
#[derive(Clone, Default)]
pub struct SharedGpu(Arc<Mutex<Option<Arc<Gpu>>>>);

#[derive(Default)]
struct Screen {
    player: Option<Player>,
}

fn view(s: &Screen, _: &mut Cx<Screen>) -> El {
    let all = el().w_full().h_full();
    match &s.player {
        Some(p) => all.native_surface(p.surface(), SurfaceFit::Stretch),
        None => all,
    }
}

pub struct Clip {
    stage: HeadlessStepper<Screen>,
    player: Player,
    frame: f64,
}

/// `size` made to fit in `largest`, never enlarged, in whole pixels.
fn fit((w, h): (u32, u32), largest: (u32, u32)) -> (u32, u32) {
    let k = (largest.0 as f64 / w as f64).min(largest.1 as f64 / h as f64).min(1.0);
    (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1))
}

impl Clip {
    pub fn open(path: &Path, largest: (u32, u32), gpu: &SharedGpu) -> Result<Clip, String> {
        let info = rune::media::probe_media(path.to_owned())?;
        let natural = info.natural_size.ok_or("no pictures in this file")?;
        let (w, h) = fit(natural, largest);
        rhema_program::avoid_shader_cache_crash();
        let size = (w as f32, h as f32);
        let app = App::new(AppSpec::new("rhema-video", size, Screen::default, view));
        let config = HeadlessStepperConfig { gpu_timestamps: false, ..HeadlessStepperConfig::default().size(size.0, size.1).scale(1.0) };
        let shared = gpu.0.lock().clone().filter(|g| !g.device.is_lost());
        let mut stage = match shared {
            Some(g) => HeadlessStepper::with_gpu(app, g, config)?,
            None => HeadlessStepper::new(app, config)?,
        };
        *gpu.0.lock() = Some(stage.gpu().clone());
        let player = Player::video_only(path.to_owned());
        player.set_looping(true);
        player.play();
        let shown = player.clone();
        stage.update(move |s, tx| {
            s.player = Some(shown);
            tx.settle();
        });
        let frame = info.frame_duration.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(USUAL_FRAME);
        Ok(Clip { stage, player, frame })
    }
}

impl Decoder for Clip {
    fn next(&mut self, dt: f64) -> Result<Option<Picture>, String> {
        self.stage.step_by(dt)?;
        if let PlayerState::Failed(why) = self.player.state() {
            return Err(why);
        }
        let read = self.stage.read_rgba_buffer();
        rhema_program::release_readback(&mut self.stage);
        let f = read?;
        if self.stage.gpu().device.is_lost() {
            return Err("the graphics device was lost".into());
        }
        Ok(Some(Picture { width: f.width, height: f.height, rgba: f.bytes.into() }))
    }

    /// Whole frames of the video, so that it never judders between them.
    fn wait(&self, at_least: f64) -> f64 {
        self.frame * (at_least / self.frame - 0.05).ceil().max(1.0)
    }
}
