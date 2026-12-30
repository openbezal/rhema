//! A headless Rune stage that renders `ProgramScene`s offscreen (spike S1): one per Look, owned
//! by the compositor thread. Readback is straight-alpha sRGB RGBA8.

use std::sync::Arc;

use rune::Gpu;
use rune::tooling::{HeadlessStepper, HeadlessStepperConfig, RgbaFrame};
use rune::{App, AppSpec, Cx, El, el};

use crate::scene::ProgramScene;
use crate::view;

/// The stage's Rune state: the scene to draw.
#[derive(Default)]
pub struct StageState {
    pub scene: Option<Arc<ProgramScene>>,
}

fn stage_view(s: &StageState, _cx: &mut Cx<StageState>) -> El {
    match &s.scene {
        Some(scene) => view::scene_el(scene),
        None => el().w_full().h_full(),
    }
}

/// Offscreen renderer for one output size.
pub struct Stage {
    stepper: HeadlessStepper<StageState>,
    width: u32,
    height: u32,
}

impl Stage {
    /// Build a stage of `width × height` px. Pass `gpu` to share one device between stages.
    pub fn new(width: u32, height: u32, gpu: Option<Arc<Gpu>>) -> Result<Stage, String> {
        if width == 0 || height == 0 || width > 7680 || height > 4320 {
            return Err(format!("bad stage size {width}x{height}"));
        }
        let (w, h) = (width as f32, height as f32);
        // The same fonts as the operator window: a theme draws here exactly as it was designed.
        let spec = AppSpec { fonts: crate::fonts::FONTS, families: crate::fonts::FAMILIES, ..AppSpec::new("rhema-program", (w, h), StageState::default, stage_view) };
        let app = App::new(spec);
        let cfg = HeadlessStepperConfig::default().size(w, h).scale(1.0).transparent(true);
        let stepper = match gpu {
            Some(g) => HeadlessStepper::with_gpu(app, g, cfg)?,
            None => HeadlessStepper::new(app, cfg)?,
        };
        Ok(Stage { stepper, width, height })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The GPU device, to share with further stages.
    pub fn gpu(&self) -> Arc<Gpu> {
        self.stepper.gpu().clone()
    }

    /// Render `scene` (applied with no animation) and read the frame back.
    pub fn render(&mut self, scene: Arc<ProgramScene>) -> Result<RgbaFrame, String> {
        if scene.width != self.width || scene.height != self.height {
            return Err(format!("scene {}x{} on a {}x{} stage", scene.width, scene.height, self.width, self.height));
        }
        self.stepper.update(move |s, tx| {
            s.scene = Some(scene);
            tx.settle();
        });
        let (frame, _) = self.stepper.step_and_read_rgba()?;
        Ok(frame)
    }
}
