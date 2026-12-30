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
        Self::compute_min(content, theme, width, height, m, 1)
    }

    /// Page for the main output (`theme` at `width × height`) so that every output in `others`
    /// (theme, width, height) can show the same pages too (OUT-07).
    ///
    /// Pages are split against the main output first. If another output cannot hold one of
    /// those pages at the smallest size its theme allows — a lower third beside a full-screen main output is
    /// the usual case — its region would clip the text: a verse cut off on air with nothing to
    /// tell the operator. The main output is then paged again with more pages (still its own
    /// wording, casing and reference) until every output fits.
    pub fn compute_shared(content: &LiveContent, theme: &Theme, width: u32, height: u32, others: &[(&Theme, u32, u32)], m: &dyn Measurer) -> Option<Pagination> {
        let pages = Self::compute(content, theme, width, height, m)?;
        if theme.overflow == OverflowPolicy::Shrink {
            return Some(pages); // the operator asked for one page, whatever it takes
        }
        let fits_all = |p: &Pagination| others.iter().all(|(t, w, h)| p.fits_look(t, *w, *h, m));
        if fits_all(&pages) {
            return Some(pages);
        }
        // Start from what the tightest output would need on its own.
        let mut need = pages.pages() + 1;
        for (t, w, h) in others {
            if !pages.fits_look(t, *w, *h, m)
                && let Some(alone) = Self::compute(content, t, *w, *h, m)
            {
                need = need.max(alone.pages());
            }
        }
        let mut best = pages;
        for min_pages in need..need + 4 {
            let Some(p) = Self::compute_min(content, theme, width, height, m, min_pages) else { break };
            let done = fits_all(&p) || p.pages() <= best.pages();
            best = p;
            if done {
                break;
            }
        }
        Some(best)
    }

    /// Whether every page fits the regions of `theme` at `width × height` at the smallest size
    /// that theme allows, i.e. whether that output can show these pages readably and in full.
    /// A lone word wider than its region cannot be helped by paging and does not count.
    pub fn fits_look(&self, theme: &Theme, width: u32, height: u32, m: &dyn Measurer) -> bool {
        self.fits_with(theme, width, height, m, true)
    }

    /// Whether any page would lose text on this output even at the smallest size, including a
    /// lone word that paging cannot help. The operator is told when this is true.
    pub fn cuts_text(&self, theme: &Theme, width: u32, height: u32, m: &dyn Measurer) -> bool {
        let geo = Geometry::new(theme, width, height);
        let (style, h) = layout::fit_reference(m, &self.reference, theme, &geo);
        let reference_cut = m.measure(&self.reference, &[], &style, geo.inner.w).1 > h + 0.5;
        reference_cut || !self.fits_with(theme, width, height, m, false)
    }

    fn fits_with(&self, theme: &Theme, width: u32, height: u32, m: &dyn Measurer, skip_lone_words: bool) -> bool {
        let geo = Geometry::new(theme, width, height);
        let (_, ref_h) = layout::fit_reference(m, &self.reference, theme, &geo);
        let regions = layout::regions(theme, &geo, ref_h, self.secondary.is_some());
        let fits = |pages: &[PageText], spec: &crate::theme::TextSpec, region: layout::Rect| {
            let base = Resolved::from_spec(spec, geo.scale, theme.verse_numbers.scale);
            // A theme that splits long verses means its "Shrink down to" size: below it, the text
            // is too small to read, so it needs another page. One that never splits may go down
            // to its floor.
            let smallest = match theme.overflow {
                OverflowPolicy::Page => layout::min_size(theme, &geo, base.size),
                OverflowPolicy::Shrink => (theme.floor_px * geo.scale).min(base.size),
            };
            pages.iter().all(|page| {
                (skip_lone_words && page.text.split_ascii_whitespace().nth(1).is_none()) || fit::fits(m, &page.text, &page.marks, &base.at(smallest), region.w, region.h)
            })
        };
        fits(&self.primary, &theme.primary, regions.primary)
            && match (&self.secondary, regions.secondary) {
                (Some(pages), Some(region)) => fits(pages, &theme.secondary_spec(), region),
                _ => true,
            }
    }

    fn compute_min(content: &LiveContent, theme: &Theme, width: u32, height: u32, m: &dyn Measurer, min_pages: usize) -> Option<Pagination> {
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
        let mut pages = fit::paginate_min(m, &ptext, &pspec.at(min), regions.primary.w, regions.primary.h, min_pages);
        let mut secondary_ranges = stext.as_ref().map(|s| fit::split_like(&ptext, &pages, s));
        // The page count normally follows the primary (OUT-10). If that leaves a secondary page
        // that cannot fit its own region even at the floor size (uneven share, or a much longer
        // translation), the region would clip it: page by the secondary instead and split the
        // primary to match, so neither language is ever cut off.
        if let (Some(s), Some(ranges), Some(region)) = (&stext, &secondary_ranges, regions.secondary) {
            let sspec = Resolved::from_spec(&theme.secondary_spec(), geo.scale, theme.verse_numbers.scale);
            let floor = (theme.floor_px * geo.scale).min(sspec.size);
            let clipped = ranges.iter().any(|r| {
                let page = s.slice(r.clone());
                !fit::fits(m, &page.text, &page.marks, &sspec.at(floor), region.w, region.h)
            });
            if clipped {
                let smin = layout::min_size(theme, &geo, sspec.size);
                let by_secondary = fit::paginate_min(m, s, &sspec.at(smin), region.w, region.h, min_pages);
                let primary_split = fit::split_like(s, &by_secondary, &ptext);
                if by_secondary.len() > pages.len() && primary_split.len() == by_secondary.len() {
                    pages = primary_split;
                    secondary_ranges = Some(by_secondary);
                }
            }
        }
        let primary_pages: Vec<PageText> = pages.iter().map(|r| ptext.slice(r.clone())).collect();
        let secondary_pages = stext.zip(secondary_ranges).map(|(s, ranges)| ranges.into_iter().map(|r| s.slice(r)).collect());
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

#[cfg(test)]
mod tests {
    use rhema_core::{Live, Passage, PassageRef, PresentRev, TranslationCode};

    use super::*;
    use crate::measure::MonoMeasurer;

    const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";
    const ESTHER_8_9_YOR: &str = "Nígbà náà ni a pe àwọn akọ̀wé ọba ní àkókò náà, ní oṣù kẹta, èyíinì ni oṣù Sifani, ní ọjọ́ kẹtàlélógún rẹ̀; a sì kọ ọ́ gẹ́gẹ́ bí gbogbo ohun tí Mordekai pàṣẹ sí àwọn Júù, àti sí àwọn baálẹ̀, àti àwọn olórí ìgbèríko tí ó wà láti India títí dé Etiopia, ẹ̀tàdínláàádóje ìgbèríko, sí olúkúlùkù ìgbèríko gẹ́gẹ́ bí ìkọ̀wé rẹ̀, àti sí olúkúlùkù ènìyàn gẹ́gẹ́ bí èdè wọn, àti sí àwọn Júù gẹ́gẹ́ bí ìkọ̀wé wọn, àti gẹ́gẹ́ bí èdè wọn.";

    fn dual(verses: u16) -> LiveContent {
        let verses: Vec<LiveVerse> = (9..9 + verses)
            .map(|v| LiveVerse { verse: PassageRef::new(17, 8, v).unwrap(), primary: ESTHER_8_9.into(), secondary: Some(ESTHER_8_9_YOR.into()) })
            .collect();
        LiveContent::Scripture {
            passage: Passage::range(verses[0].verse, verses.last().unwrap().verse.verse).unwrap(),
            primary: TranslationCode::new("KJV").unwrap(),
            secondary: Some(TranslationCode::new("YOR").unwrap()),
            verses,
        }
    }

    fn single(verses: u16, text: &str) -> LiveContent {
        let verses: Vec<LiveVerse> = (1..=verses).map(|v| LiveVerse { verse: PassageRef::new(43, 3, v).unwrap(), primary: text.into(), secondary: None }).collect();
        LiveContent::Scripture {
            passage: Passage::range(verses[0].verse, verses.last().unwrap().verse.verse).unwrap(),
            primary: TranslationCode::new("KJV").unwrap(),
            secondary: None,
            verses,
        }
    }

    /// OUT-07: every output shows the same pages. Pages used to be split for the main output
    /// only, so a full-screen main output with a lower-third NDI output beside it (the usual
    /// rig) put eight ordinary verses on one page and the lower third cut off the last lines.
    #[test]
    fn shared_pages_fit_every_output_not_just_the_main_one() {
        let m = MonoMeasurer;
        const JOHN_3_16: &str = "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life.";
        let (main, lower) = (Theme::classic_dark(), Theme::lower_thirds());
        let content = single(8, JOHN_3_16);
        let alone = Pagination::compute(&content, &main, 1920, 1080, &m).unwrap();
        assert!(!alone.fits_look(&lower, 1920, 1080, &m), "precondition: the main output's own pages overflow the lower third");

        let shared = Pagination::compute_shared(&content, &main, 1920, 1080, &[(&lower, 1920, 1080)], &m).unwrap();
        assert!(shared.pages() > alone.pages());
        assert_eq!(shared.reference, alone.reference, "still the main output's reference line");
        let words: usize = shared.primary.iter().map(|pg| pg.text.split_ascii_whitespace().count()).sum();
        assert_eq!(words, 8 * JOHN_3_16.split_ascii_whitespace().count(), "every word exactly once");
        let state = ProgramState { live: Live { rev: PresentRev(1), content: content.clone(), by_operator: true }, on_air: true, black: false };
        for (theme, look) in [(main.clone(), LookSpec::opaque(1920, 1080)), (lower.clone(), LookSpec::keyed(1920, 1080))] {
            let theme = Arc::new(theme);
            for page in 0..shared.pages() {
                let l = layout::layout(&ProgramScene::derive(&state, &theme, &look, Some(&shared), page), &m);
                assert!(l.primary.unwrap().fits, "{}: page {page} of {} is clipped", theme.id, shared.pages());
            }
        }
        // Nothing changes when every output already has room, or when there is only one output.
        let short = single(1, JOHN_3_16);
        assert_eq!(Pagination::compute_shared(&short, &main, 1920, 1080, &[(&lower, 1920, 1080)], &m), Pagination::compute(&short, &main, 1920, 1080, &m));
        assert_eq!(Pagination::compute_shared(&content, &main, 1920, 1080, &[], &m), Some(alone));
        // "Fit long verses to one page" on the main theme is the operator's choice and stays.
        let mut one_page = main.clone();
        one_page.overflow = OverflowPolicy::Shrink;
        let one = Pagination::compute_shared(&content, &one_page, 1920, 1080, &[(&lower, 1920, 1080)], &m).unwrap();
        assert_eq!(one.pages(), 1);
        // What cannot be shown whole is reported, per output.
        assert!(one.cuts_text(&lower, 1920, 1080, &m));
        assert!(!shared.cuts_text(&lower, 1920, 1080, &m) && !shared.cuts_text(&main, 1920, 1080, &m));
        let word = Pagination::compute(&single(1, &"a".repeat(400)), &lower, 640, 360, &m).unwrap();
        assert!(word.fits_look(&lower, 640, 360, &m) && word.cuts_text(&lower, 640, 360, &m), "a lone word too wide to fit is still reported");
    }

    /// OUT-10: each language fits its own region. The page count used to come from the primary
    /// alone, so with an uneven share (10–90 % is allowed) the secondary was clipped by its
    /// region: a truncated verse on air with nothing to tell the operator.
    #[test]
    fn dual_language_pages_never_clip_either_language() {
        let m = MonoMeasurer;
        for share in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
            for mut theme in Theme::builtins() {
                theme.dual.primary_share = share;
                for verses in [1u16, 3] {
                    for (w, h) in [(1920u32, 1080u32), (1280, 720)] {
                        let what = format!("{} share={share} verses={verses} {w}x{h}", theme.id);
                        let content = dual(verses);
                        let p = Pagination::compute(&content, &theme, w, h, &m).unwrap();
                        let sec = p.secondary.as_ref().unwrap();
                        assert_eq!(sec.len(), p.primary.len(), "{what}: same page count in both languages");
                        let words = |pages: &[PageText]| pages.iter().map(|pg| pg.text.split_ascii_whitespace().count()).sum::<usize>();
                        assert_eq!(words(&p.primary), verses as usize * ESTHER_8_9.split_ascii_whitespace().count(), "{what}: primary words");
                        assert_eq!(words(sec), verses as usize * ESTHER_8_9_YOR.split_ascii_whitespace().count(), "{what}: secondary words");
                        let state = ProgramState { live: Live { rev: PresentRev(1), content, by_operator: true }, on_air: true, black: false };
                        let theme = Arc::new(theme.clone());
                        for page in 0..p.pages() {
                            let scene = ProgramScene::derive(&state, &theme, &LookSpec::opaque(w, h), Some(&p), page);
                            let l = layout::layout(&scene, &m);
                            // (A lone word wider than a very narrow region cannot be helped by paging.)
                            for (lang, b) in [("primary", l.primary.unwrap()), ("secondary", l.secondary.unwrap())] {
                                let lone_word = b.text.text.split_ascii_whitespace().count() == 1;
                                assert!(b.fits || lone_word, "{what}: {lang} clipped on page {page} of {}: {:?}", p.pages(), b.text.text);
                            }
                        }
                    }
                }
            }
        }
    }
}
