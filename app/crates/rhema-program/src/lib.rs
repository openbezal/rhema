//! Program scenes to Rune elements: themes, fit-to-box, dual language, clear modes.
//!
//! `ProgramState` (rhema-core) + [`Theme`] + [`LookSpec`] → [`ProgramScene`] → [`SceneLayout`]
//! (deterministic geometry, testable with a fake [`Measurer`]) → Rune `El` → [`Stage`]
//! (headless offscreen render, straight-alpha RGBA).

pub mod fit;
pub mod fonts;
pub mod layout;
pub mod measure;
pub mod sanitize;
pub mod scene;
pub mod stage;
pub mod theme;
pub mod view;

pub use fit::PageText;
pub use layout::{Rect, SceneLayout, layout};
pub use measure::{Measurer, MonoMeasurer, Resolved, RuneMeasurer};
pub use scene::{Backdrop, BackgroundImage, KeyedBlack, LookSpec, Pagination, ProgramScene, SceneText};
pub use stage::{Stage, avoid_shader_cache_crash, release_readback};
pub use theme::{Background, FracRect, FreeBoxes, Rgba, Theme, Transition};
pub use view::{decode_stamp, scene_el};
