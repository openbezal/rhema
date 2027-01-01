//! `ProgramScene`: what one output Look shows, derived from `ProgramState` + theme + Look.
//!
//! Rules (OUT-50..53, core `ClearMode` docs):
//! - Black covers everything: opaque black on opaque outputs; on keyed outputs transparent by
//!   default (`KeyedBlack::Transparent`, open question B9) or opaque black when configured.
//! - Off air shows the Clear picture (Transparent semantics).
//! - `Cleared(Transparent)`: keyed outputs α = 0; opaque outputs show the theme background.
//! - `Cleared(Black)`: opaque black. `Cleared(Background)`: theme background, no text or plates.

use std::sync::Arc;

use rhema_core::{ClearMode, LiveContent, LiveVerse, ProgramState, SongCue};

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

/// The decoded picture for `Background::Image`, or the one a `Background::Video` is at now.
/// Compared by asset id and step.
#[derive(Clone)]
pub struct BackgroundImage {
    pub asset: String,
    pub pixels: rune::Pixels,
    /// Which picture of a video this is; 0 for an image and for a video's still.
    pub step: u64,
}

impl PartialEq for BackgroundImage {
    fn eq(&self, other: &Self) -> bool {
        self.asset == other.asset && self.step == other.step
    }
}

impl std::fmt::Debug for BackgroundImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundImage").field("asset", &self.asset).field("step", &self.step).finish()
    }
}

/// The verse text on one page.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneText {
    pub reference: String,
    pub primary: PageText,
    pub secondary: Option<PageText>,
    /// 0-based page shown, and total pages, on this output.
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

/// How one output splits one Live content: against its own theme and size, so an output with
/// room keeps a verse whole while a lower third beside it needs two or three parts (OUT-07).
#[derive(Clone, Debug, PartialEq)]
pub struct Pagination {
    pub reference: String,
    pub primary: Vec<PageText>,
    pub secondary: Option<Vec<PageText>>,
    /// Never split, so it may shrink as far as the theme's smallest size (SONG-83).
    pub whole: bool,
}

impl Pagination {
    pub fn pages(&self) -> usize {
        self.primary.len().max(1)
    }

    /// Where each page ends, as a count of the words of the verses up to there. Verse numbers are
    /// not counted. It lets the desk mark a page in its own copy of the text, whatever the theme
    /// does to the letters.
    pub fn word_ends(&self) -> (Vec<usize>, Option<Vec<usize>>) {
        let ends = |pages: &[PageText]| {
            pages
                .iter()
                .scan(0, |sum, p| {
                    *sum += p.text.split_whitespace().count().saturating_sub(p.marks.len());
                    Some(*sum)
                })
                .collect()
        };
        (ends(&self.primary), self.secondary.as_deref().map(ends))
    }

    /// Split the verses of `content` for `theme` at `width × height`, so that every page fits at
    /// or above the theme's "Shrink down to" size. `None` for Cleared.
    pub fn compute(content: &LiveContent, theme: &Theme, width: u32, height: u32, m: &dyn Measurer) -> Option<Pagination> {
        let mut best = Self::compute_min(content, theme, width, height, m, 1)?;
        // One language can fit while the other, split to match it, does not: use more pages
        // until both do.
        while theme.overflow == OverflowPolicy::Page && !best.fits_with(theme, width, height, m, true) {
            let more = best.pages() + (best.pages() / 4).max(1);
            match Self::compute_min(content, theme, width, height, m, more) {
                Some(p) if p.pages() > best.pages() => best = p,
                _ => break, // no smaller pages to be had
            }
        }
        Some(best)
    }

    /// Whether any page would lose text on this output even at the smallest size, including a
    /// lone word that paging cannot help. The operator is told when this is true.
    pub fn cuts_text(&self, theme: &Theme, width: u32, height: u32, m: &dyn Measurer) -> bool {
        let geo = Geometry::new(theme, width, height);
        let (style, size) = layout::fit_reference(m, &self.reference, theme, &geo);
        let place = layout::regions(theme, &geo, size, self.secondary.is_some()).reference;
        let reference_cut = m.measure(&self.reference, &[], &style, place.w).1 > place.h + 0.5;
        reference_cut || !self.fits_with(theme, width, height, m, false)
    }

    fn fits_with(&self, theme: &Theme, width: u32, height: u32, m: &dyn Measurer, skip_lone_words: bool) -> bool {
        let geo = Geometry::new(theme, width, height);
        let (_, ref_size) = layout::fit_reference(m, &self.reference, theme, &geo);
        let regions = layout::regions(theme, &geo, ref_size, self.secondary.is_some());
        let fits = |pages: &[PageText], spec: &crate::theme::TextSpec, region: layout::Rect| {
            let base = Resolved::from_spec(spec, geo.scale, theme.verse_numbers.scale);
            // A theme that splits long verses means its "Shrink down to" size: below it, the text
            // is too small to read, so it needs another page. One that never splits may go down
            // to its floor.
            let smallest = match theme.overflow {
                OverflowPolicy::Page if !self.whole => layout::min_size(theme, &geo, base.size),
                _ => (theme.floor_px * geo.scale).min(base.size),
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
        let (passage, book, primary, secondary, verses) = match content {
            LiveContent::Scripture { passage, book, primary, secondary, verses } => (passage, book, primary, secondary, verses),
            LiveContent::Song(cue) => return Self::of_song(cue, theme),
            LiveContent::Cleared(_) => return None,
        };
        // A verse the reference does not name is named by its words.
        let numbers = theme.hide_verse || theme.verse_numbers.show && verses.len() > 1;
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
        let mut reference = match book {
            Some(name) => passage.named(name),
            None => passage.to_string(),
        };
        if theme.hide_verse
            && let Some((chapter, _)) = reference.rsplit_once(':')
        {
            reference.truncate(chapter.len());
        }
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
        let (_, ref_size) = layout::fit_reference(m, &reference, theme, &geo);
        let regions = layout::regions(theme, &geo, ref_size, stext.is_some());
        let pspec = Resolved::from_spec(&theme.primary, geo.scale, theme.verse_numbers.scale);
        let min = layout::min_size(theme, &geo, pspec.size);
        if theme.overflow == OverflowPolicy::Shrink {
            return Some(Pagination { reference, primary: vec![ptext], secondary: stext.map(|s| vec![s]), whole: true });
        }
        let mut pages = fit::paginate_min(m, &ptext, &pspec.at(min), regions.primary.w, regions.primary.h, min_pages);
        let mut secondary_ranges = stext.as_ref().map(|s| fit::split_like(&ptext, &pages, s));
        // The page count normally follows the primary (OUT-10). If that leaves a secondary page
        // that cannot fit its own region at the smallest size allowed (uneven share, or a much longer
        // translation), the region would clip it: page by the secondary instead and split the
        // primary to match, so neither language is ever cut off.
        if let (Some(s), Some(ranges), Some(region)) = (&stext, &secondary_ranges, regions.secondary) {
            let sspec = Resolved::from_spec(&theme.secondary_spec(), geo.scale, theme.verse_numbers.scale);
            let smin = layout::min_size(theme, &geo, sspec.size);
            let clipped = ranges.iter().any(|r| {
                let page = s.slice(r.clone());
                !fit::fits(m, &page.text, &page.marks, &sspec.at(smin), region.w, region.h)
            });
            if clipped {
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
        Some(Pagination { reference, primary: primary_pages, secondary: secondary_pages, whole: false })
    }

    /// A song slide is one part on every output (SONG-83): the operator chose its lines. The
    /// caption goes where a second language would. `None` for Blank: only the background.
    fn of_song(cue: &SongCue, theme: &Theme) -> Option<Pagination> {
        if cue.words.trim().is_empty() {
            return None;
        }
        let text = |s: &str, upper: bool| {
            let t = PageText::plain(s);
            vec![if upper { t.uppercased() } else { t }]
        };
        let caption = cue.caption.as_deref().filter(|c| !c.trim().is_empty());
        Some(Pagination {
            reference: String::new(),
            primary: text(&cue.words, theme.primary.uppercase),
            secondary: caption.map(|c| text(c, theme.secondary_spec().uppercase)),
            whole: true,
        })
    }
}

impl ProgramScene {
    /// Derive the scene for one Look. `pages` comes from [`Pagination::compute`] for the same
    /// Look. `page` is the step every output shares: a Look with fewer pages stays on its last.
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
            (LiveContent::Scripture { .. } | LiveContent::Song(_), Some(p)) => {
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
            // Blank, or scripture without pagination (the caller always paginates): the background.
            (LiveContent::Scripture { .. } | LiveContent::Song(_), None) => {}
        }
        scene
    }

    /// Convenience for single-Look use and tests: paginate against this Look itself.
    pub fn compose(state: &ProgramState, theme: &Arc<Theme>, look: &LookSpec, page: usize, m: &dyn Measurer) -> ProgramScene {
        let pages = Pagination::compute(&state.live.content, theme, look.width, look.height, m);
        Self::derive(state, theme, look, pages.as_ref(), page)
    }

    /// Whether `other` is the same scene, except perhaps for which picture its video is at.
    pub fn same_apart_from_video(&self, other: &ProgramScene) -> bool {
        (self.width, self.height, self.backdrop, self.stamp) == (other.width, other.height, other.backdrop, other.stamp) && self.text == other.text && self.theme == other.theme
    }

    /// The video both scenes show behind the words in the same way.
    pub fn shares_video(&self, other: &ProgramScene) -> bool {
        (self.backdrop, other.backdrop) == (Backdrop::Theme, Backdrop::Theme)
            && self.theme.background.video().is_some()
            && self.theme.background == other.theme.background
            && self.image.is_some()
            && other.image.is_some()
    }

    /// Only the words and their boxes, over nothing.
    pub fn words_only(&self) -> ProgramScene {
        let theme = Theme { background: crate::theme::Background::Transparent, ..(*self.theme).clone() };
        ProgramScene { theme: Arc::new(theme), image: None, ..self.clone() }
    }

    /// Only what is behind the words.
    pub fn background_only(&self) -> ProgramScene {
        ProgramScene { text: None, ..self.clone() }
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
            book: None,
            primary: TranslationCode::new("KJV").unwrap(),
            secondary: Some(TranslationCode::new("YOR").unwrap()),
            verses,
        }
    }

    fn single(verses: u16, text: &str) -> LiveContent {
        let verses: Vec<LiveVerse> = (1..=verses).map(|v| LiveVerse { verse: PassageRef::new(43, 3, v).unwrap(), primary: text.into(), secondary: None }).collect();
        LiveContent::Scripture {
            passage: Passage::range(verses[0].verse, verses.last().unwrap().verse.verse).unwrap(),
            book: None,
            primary: TranslationCode::new("KJV").unwrap(),
            secondary: None,
            verses,
        }
    }

    fn song(words: &str, caption: Option<&str>) -> LiveContent {
        LiveContent::Song(Arc::new(SongCue {
            key: rhema_core::CueKey("1".into()),
            item: 0,
            chip: 1,
            title: "A song".into(),
            group: "Verse 1".into(),
            words: words.into(),
            caption: caption.map(Into::into),
            number: 1,
            total: 2,
            sung: true,
        }))
    }

    /// SONG-83, SONG-77: a slide is never split again and has no reference; Blank has no words.
    #[test]
    fn a_song_slide_is_one_part_on_every_output() {
        let m = MonoMeasurer;
        let long = ["We lift our voices in the morning light"; 12].join("\n");
        for theme in Theme::builtins() {
            let theme = Arc::new(theme);
            for (words, caption) in [("Line one\nLine two", None), ("Line one\nLine two", Some("What it means")), (&*long, None)] {
                let content = song(words, caption);
                let p = Pagination::compute(&content, &theme, 1920, 1080, &m).unwrap();
                assert_eq!((p.pages(), &*p.primary[0].text), (1, words), "{}", theme.id);
                let state = ProgramState { live: Live { rev: PresentRev(1), content, by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
                let l = layout::layout(&ProgramScene::derive(&state, &theme, &LookSpec::keyed(1920, 1080), Some(&p), 3), &m);
                let words = l.primary.unwrap();
                assert!(l.reference.is_none() && l.reference_plate.is_none());
                assert_eq!(l.secondary.map(|b| b.text.text), caption.map(str::to_owned));
                assert_eq!(p.cuts_text(&theme, 1920, 1080, &m), !words.fits, "{}: the desk is told exactly when words are cut", theme.id);
            }
            let blank = song("", None);
            assert!(Pagination::compute(&blank, &theme, 1920, 1080, &m).is_none());
            let state = ProgramState { live: Live { rev: PresentRev(1), content: blank, by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
            let s = ProgramScene::compose(&state, &theme, &LookSpec::opaque(1920, 1080), 0, &m);
            assert!(s.text.is_none() && s.backdrop == Backdrop::Theme);
        }
    }

    const JOHN_3_16: &str = "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life.";

    /// OUT-07: each output splits for itself, and an output with fewer parts stays on its last.
    #[test]
    fn each_output_splits_for_itself_and_stays_on_its_last_part() {
        let m = MonoMeasurer;
        let content = single(8, JOHN_3_16);
        let state = ProgramState { live: Live { rev: PresentRev(1), content: content.clone(), by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
        let full = (Arc::new(Theme::classic_dark()), LookSpec::opaque(1920, 1080));
        let lower = (Arc::new(Theme::lower_thirds()), LookSpec::keyed(1920, 1080));
        let parts = |l: &(Arc<Theme>, LookSpec)| Pagination::compute(&content, &l.0, l.1.width, l.1.height, &m).unwrap();
        let (few, many) = (parts(&full), parts(&lower));
        assert!(few.pages() < many.pages());
        for (look, p) in [(&full, &few), (&lower, &many)] {
            let words: usize = p.primary.iter().map(|pg| pg.text.split_ascii_whitespace().count()).sum();
            assert_eq!(words, 8 * JOHN_3_16.split_ascii_whitespace().count(), "every word exactly once");
            assert!(!p.cuts_text(&look.0, 1920, 1080, &m));
            for page in 0..p.pages() {
                let l = layout::layout(&ProgramScene::derive(&state, &look.0, &look.1, Some(p), page), &m);
                assert!(l.primary.unwrap().fits, "{}: part {page} of {} is clipped", look.0.id, p.pages());
            }
        }
        let at = |step| ProgramScene::derive(&state, &full.0, &full.1, Some(&few), step);
        assert_eq!(at(few.pages() - 1), at(many.pages() - 1), "the same picture, so nothing is drawn again");
    }

    #[test]
    fn what_cannot_be_shown_whole_is_reported() {
        let m = MonoMeasurer;
        let mut lower = Theme::lower_thirds();
        let word = Pagination::compute(&single(1, &"a".repeat(400)), &lower, 640, 360, &m).unwrap();
        assert!(word.cuts_text(&lower, 640, 360, &m), "a lone word too wide for its region");
        // "Fit long verses to one page" is the operator's choice, and stays one page.
        lower.overflow = OverflowPolicy::Shrink;
        let one = Pagination::compute(&single(8, JOHN_3_16), &lower, 1920, 1080, &m).unwrap();
        assert_eq!(one.pages(), 1);
        assert!(one.cuts_text(&lower, 1920, 1080, &m));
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
                        let state = ProgramState { live: Live { rev: PresentRev(1), content, by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
                        let theme = Arc::new(theme.clone());
                        for page in 0..p.pages() {
                            let scene = ProgramScene::derive(&state, &theme, &LookSpec::opaque(w, h), Some(&p), page);
                            let l = layout::layout(&scene, &m);
                            // (A lone word wider than a very narrow region cannot be helped by paging.)
                            let geo = Geometry::new(&theme, w, h);
                            let sizes = [theme.primary.size, theme.secondary_spec().size].map(|s| layout::min_size(&theme, &geo, s * geo.scale));
                            for (lang, b, min) in [("primary", l.primary.unwrap(), sizes[0]), ("secondary", l.secondary.unwrap(), sizes[1])] {
                                let lone_word = b.text.text.split_ascii_whitespace().count() == 1;
                                assert!(lone_word || b.style.size >= min - 0.5, "{what}: {lang} is {} on page {page}, below {min}", b.style.size);
                                assert!(b.fits || lone_word, "{what}: {lang} clipped on page {page} of {}: {:?}", p.pages(), b.text.text);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Issue 138: the church's own name for the book, and the verse number with the words instead.
    #[test]
    fn a_book_has_the_name_it_was_given_and_the_reference_can_stop_at_the_chapter() {
        let split = |content: &LiveContent, hide: bool| {
            let mut theme = Theme::classic_dark();
            theme.show_translation = false;
            theme.hide_verse = hide;
            let p = Pagination::compute(content, &theme, 1920, 1080, &MonoMeasurer).unwrap();
            (p.reference, p.primary[0].text.replace('\u{a0}', " "))
        };
        let mut one = single(1, "word");
        assert_eq!(split(&one, false), ("John 3:1".into(), "word".into()));
        assert_eq!(split(&one, true), ("John 3".into(), "1 word".into()));
        assert_eq!(split(&single(2, "word"), true), ("John 3".into(), "1 word 2 word".into()));
        if let LiveContent::Scripture { book, .. } = &mut one {
            *book = Some("Johannu".into());
        }
        assert_eq!(split(&one, false).0, "Johannu 3:1");
        assert_eq!(split(&one, true).0, "Johannu 3");
    }
}
