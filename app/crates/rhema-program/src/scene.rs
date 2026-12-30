//! `ProgramScene`: what one output Look shows, derived from `ProgramState` + theme + Look.
//!
//! Rules (OUT-50..53, core `ClearMode` docs):
//! - Black covers everything: opaque black on opaque outputs; on keyed outputs transparent by
//!   default (`KeyedBlack::Transparent`, open question B9) or opaque black when configured.
//! - Off air shows the Clear picture (Transparent semantics).
//! - `Cleared(Transparent)`: keyed outputs α = 0; opaque outputs show the theme background.
//! - `Cleared(Black)`: opaque black. `Cleared(Background)`: theme background, no text or plates.

use std::sync::Arc;

use rhema_core::{ClearMode, LiveContent, LiveVerse, ProgramState};

use crate::fit::{self, PageText};
use crate::layout::{self, Geometry};
use crate::measure::{Measurer, Resolved};
use crate::theme::{OverflowPolicy, Theme};

/// What Black shows on a keyed output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyedBlack {
    #[default]
    Transparent,
    Opaque,
}

/// The parts of an output's configuration that change its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LookSpec {
    pub width: u32,
    pub height: u32,
    /// Whether the output carries alpha downstream (`straight` / `premultiplied`).
    pub keyed: bool,
    pub keyed_black: KeyedBlack,
    /// Draw the probe sequence stamp (OUT-91) in the top-left corner.
    pub stamp: bool,
}

impl LookSpec {
    pub fn opaque(width: u32, height: u32) -> Self {
        LookSpec { width, height, keyed: false, keyed_black: KeyedBlack::Transparent, stamp: false }
    }
    pub fn keyed(width: u32, height: u32) -> Self {
        LookSpec { keyed: true, ..Self::opaque(width, height) }
    }
}

/// What sits behind the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backdrop {
    /// Fully transparent (α = 0).
    Transparent,
    /// Opaque black.
    Black,
    /// The theme's background.
    Theme,
}

/// A decoded background image for `Background::Image`. Compared by asset id.
#[derive(Clone)]
pub struct BackgroundImage {
    pub asset: String,
    pub pixels: rune::Pixels,
}

impl PartialEq for BackgroundImage {
    fn eq(&self, other: &Self) -> bool {
        self.asset == other.asset
    }
}

impl std::fmt::Debug for BackgroundImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundImage").field("asset", &self.asset).finish()
    }
}

/// The verse text on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneText {
    pub reference: String,
    pub primary: PageText,
    pub secondary: Option<PageText>,
    /// 0-based page shown, and total pages (for the Live monitor's "page 2 / 3").
    pub page: usize,
    pub pages: usize,
}

/// Everything one Look renders. Equal scenes render identical pixels, so the compositor skips
/// a render when the new scene equals the last one (OUT-01).
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramScene {
    pub width: u32,
    pub height: u32,
    pub theme: Arc<Theme>,
    pub backdrop: Backdrop,
    pub text: Option<SceneText>,
    pub image: Option<BackgroundImage>,
    /// Probe stamp value (16 bits as blocks), when the Look asks for one.
    pub stamp: Option<u16>,
}

/// Page breaks for one Live content, computed once against the main output's theme and size
/// (OUT-07) and shared by every Look.
#[derive(Clone, Debug, PartialEq)]
pub struct Pagination {
    pub reference: String,
    pub primary: Vec<PageText>,
    pub secondary: Option<Vec<PageText>>,
}

impl Pagination {
    pub fn pages(&self) -> usize {
        self.primary.len().max(1)
    }

    /// Page the verses of `content` for `theme` at `width × height`. `None` for Cleared.
    pub fn compute(content: &LiveContent, theme: &Theme, width: u32, height: u32, m: &dyn Measurer) -> Option<Pagination> {
        let LiveContent::Scripture { passage, primary, secondary, verses } = content else {
            return None;
        };
        let numbers = theme.verse_numbers.show && verses.len() > 1;
        let mut ptext = PageText::from_verses(verses.iter().map(|v| (v.verse.verse, &*v.primary)), numbers);
        let sec_verses: Vec<&LiveVerse> = verses.iter().filter(|v| v.secondary.is_some()).collect();
        let mut stext = (!sec_verses.is_empty())
            .then(|| PageText::from_verses(sec_verses.iter().map(|v| (v.verse.verse, v.secondary.as_deref().unwrap_or_default())), numbers));
        if theme.primary.uppercase {
            ptext = ptext.uppercased();
        }
        if let Some(s) = &mut stext
            && theme.secondary_spec().uppercase
        {
            *s = s.uppercased();
        }
        let mut reference = passage.to_string();
        if theme.show_translation {
            match (secondary, &stext) {
                (Some(code), Some(_)) => reference.push_str(&format!(" · {primary} · {code}")),
                _ => reference.push_str(&format!(" · {primary}")),
            }
        }
        if theme.reference.uppercase {
            reference = reference.to_uppercase();
        }
        let geo = Geometry::new(theme, width, height);
        let (ref_style, ref_h) = layout::fit_reference(m, &reference, theme, &geo);
        let _ = ref_style;
        let regions = layout::regions(theme, &geo, ref_h, stext.is_some());
        let pspec = Resolved::from_spec(&theme.primary, geo.scale, theme.verse_numbers.scale);
        let min = layout::min_size(theme, &geo, pspec.size);
        if theme.overflow == OverflowPolicy::Shrink {
            return Some(Pagination { reference, primary: vec![ptext], secondary: stext.map(|s| vec![s]) });
        }
        let pages = fit::paginate(m, &ptext, &pspec.at(min), regions.primary.w, regions.primary.h);
        let primary_pages: Vec<PageText> = pages.iter().map(|r| ptext.slice(r.clone())).collect();
        let secondary_pages = stext.map(|s| fit::split_like(&ptext, &pages, &s).into_iter().map(|r| s.slice(r)).collect());
        Some(Pagination { reference, primary: primary_pages, secondary: secondary_pages })
    }
}

impl ProgramScene {
    /// Derive the scene for one Look. `pages` comes from [`Pagination::compute`] for the main
    /// output; `page` is clamped to the available pages.
    pub fn derive(state: &ProgramState, theme: &Arc<Theme>, look: &LookSpec, pages: Option<&Pagination>, page: usize) -> ProgramScene {
        let clear = |mode: ClearMode| match mode {
            ClearMode::Transparent if look.keyed => Backdrop::Transparent,
            ClearMode::Transparent | ClearMode::Background => Backdrop::Theme,
            ClearMode::Black => Backdrop::Black,
        };
        let mut scene = ProgramScene {
            width: look.width,
            height: look.height,
            theme: theme.clone(),
            backdrop: Backdrop::Theme,
            text: None,
            image: None,
            stamp: None,
        };
        if state.black {
            scene.backdrop = if look.keyed && look.keyed_black == KeyedBlack::Transparent { Backdrop::Transparent } else { Backdrop::Black };
            return scene;
        }
        if !state.on_air {
            scene.backdrop = clear(ClearMode::Transparent);
            return scene;
        }
        match (&state.live.content, pages) {
            (LiveContent::Cleared(mode), _) => scene.backdrop = clear(*mode),
            (LiveContent::Scripture { .. }, Some(p)) => {
                let n = p.pages();
                let page = page.min(n - 1);
                scene.text = Some(SceneText {
                    reference: p.reference.clone(),
                    primary: p.primary.get(page).cloned().unwrap_or_default(),
                    secondary: p.secondary.as_ref().map(|s| s.get(page).cloned().unwrap_or_default()),
                    page,
                    pages: n,
                });
            }
            // Scripture without pagination: show the background (the caller always paginates).
            (LiveContent::Scripture { .. }, None) => {}
        }
        scene
    }

    /// Convenience for single-Look use and tests: paginate against this Look itself.
    pub fn compose(state: &ProgramState, theme: &Arc<Theme>, look: &LookSpec, page: usize, m: &dyn Measurer) -> ProgramScene {
        let pages = Pagination::compute(&state.live.content, theme, look.width, look.height, m);
        Self::derive(state, theme, look, pages.as_ref(), page)
    }

    /// Whether every pixel of this scene is transparent.
    pub fn is_fully_transparent(&self) -> bool {
        self.text.is_none()
            && self.stamp.is_none()
            && match self.backdrop {
                Backdrop::Transparent => true,
                Backdrop::Black => false,
                Backdrop::Theme => matches!(self.theme.background, crate::theme::Background::Transparent),
            }
    }
}
