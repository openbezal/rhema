//! Headless render tests: real Rune offscreen frames, pixel-sampled (ARCH §10, OUT acceptance).

use std::sync::Arc;

use rhema_core::{ClearMode, Live, LiveContent, LiveVerse, Passage, PassageRef, PresentRev, ProgramState, TranslationCode};
use rhema_program::layout::Geometry;
use rhema_program::{LookSpec, Pagination, ProgramScene, Rgba, RuneMeasurer, Stage, Theme, decode_stamp, layout};
use rune::tooling::RgbaFrame;

const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";
const GEN_1_1_YOR: &str = "Ní àtètèkọ́ṣe Ọlọ́run dá àwọn ọ̀run àti ayé.";

fn verse(book: u8, ch: u16, v: u16, text: &str, secondary: Option<&str>) -> LiveVerse {
    LiveVerse { verse: PassageRef::new(book, ch, v).unwrap(), primary: text.into(), secondary: secondary.map(Into::into) }
}

fn scripture(verses: Vec<LiveVerse>, secondary: Option<&str>) -> LiveContent {
    let first = verses[0].verse;
    let passage = Passage::range(first, verses.last().unwrap().verse.verse).unwrap();
    LiveContent::Scripture {
        passage,
        book: None,
        primary: TranslationCode::new("KJV").unwrap(),
        secondary: secondary.map(|c| TranslationCode::new(c).unwrap()),
        verses,
    }
}

fn state(content: LiveContent, on_air: bool, black: bool) -> ProgramState {
    ProgramState { live: Live { rev: PresentRev(1), content, by_operator: true }, on_air, black, desk: rhema_core::Desk::Bible, other: None }
}

fn px(f: &RgbaFrame, x: u32, y: u32) -> [u8; 4] {
    f.pixel(x, y).unwrap()
}

fn corners(f: &RgbaFrame) -> [[u8; 4]; 4] {
    let (w, h) = (f.width - 1, f.height - 1);
    [px(f, 0, 0), px(f, w, 0), px(f, 0, h), px(f, w, h)]
}

fn render(stage: &mut Stage, st: &ProgramState, theme: Theme, look: LookSpec) -> (Arc<ProgramScene>, RgbaFrame) {
    let scene = Arc::new(ProgramScene::compose(st, &Arc::new(theme), &look, 0, &RuneMeasurer));
    let f = stage.render(scene.clone()).unwrap();
    (scene, f)
}

#[test]
fn clear_modes_and_black_sample_exactly() {
    let mut stage = Stage::new(640, 360, None).unwrap();
    let john = scripture(vec![verse(43, 3, 16, "For God so loved the world, that he gave his only begotten Son.", None)], None);
    let keyed = LookSpec::keyed(640, 360);
    let opaque = LookSpec::opaque(640, 360);

    // Content first, so every following check also proves the change landed with no animation.
    let (_, f) = render(&mut stage, &state(john.clone(), true, false), Theme::modern_light(), opaque);
    assert_eq!(corners(&f)[0], [0xf4, 0xf2, 0xee, 255]);

    let (_, f) = render(&mut stage, &state(LiveContent::Cleared(ClearMode::Transparent), true, false), Theme::modern_light(), keyed);
    assert!(f.bytes.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 0]), "transparent clear on keyed output must be all zero");

    let (_, f) = render(&mut stage, &state(LiveContent::Cleared(ClearMode::Black), true, false), Theme::modern_light(), keyed);
    assert!(corners(&f).iter().all(|p| *p == [0, 0, 0, 255]));

    let (_, f) = render(&mut stage, &state(LiveContent::Cleared(ClearMode::Background), true, false), Theme::modern_light(), opaque);
    assert!(f.bytes.as_chunks::<4>().0.iter().all(|p| *p == [0xf4, 0xf2, 0xee, 255]), "background clear has no text");

    // Transparent clear on an opaque output shows the theme background.
    let (_, f) = render(&mut stage, &state(LiveContent::Cleared(ClearMode::Transparent), true, false), Theme::modern_light(), opaque);
    assert_eq!(corners(&f)[3], [0xf4, 0xf2, 0xee, 255]);

    // Black over content: transparent on keyed (default), opaque black on opaque outputs.
    let (_, f) = render(&mut stage, &state(john.clone(), true, true), Theme::modern_light(), keyed);
    assert!(f.bytes.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 0]));
    let (_, f) = render(&mut stage, &state(john.clone(), true, true), Theme::modern_light(), opaque);
    assert!(f.bytes.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]), "black covers everything");

    // Off air shows the clear picture, never the content.
    let (_, f) = render(&mut stage, &state(john, false, false), Theme::lower_thirds(), keyed);
    assert!(f.bytes.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 0]));
}

#[test]
fn long_verse_stays_inside_its_box() {
    for (w, h) in [(1920u32, 1080u32), (1280, 720)] {
        let mut stage = Stage::new(w, h, None).unwrap();
        let theme = Theme::modern_light();
        let look = LookSpec::opaque(w, h);
        let st = state(scripture(vec![verse(17, 8, 9, ESTHER_8_9, None)], None), true, false);
        let (scene, f) = render(&mut stage, &st, theme.clone(), look);
        let l = layout(&scene, &RuneMeasurer);
        let p = l.primary.as_ref().unwrap();
        assert!(p.fits, "{w}x{h}: Esther 8:9 must fit (shrink or page)");
        // Every pixel outside the text block is untouched background (no overflow anywhere).
        let inner = Geometry::new(&theme, w, h).inner;
        let bg = [0xf4, 0xf2, 0xee, 255];
        let mut outside_ink = 0usize;
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let inside = fx >= inner.x - 2.0 && fx <= inner.x + inner.w + 2.0 && fy >= inner.y - 2.0 && fy <= inner.y + inner.h + 2.0;
                if !inside && px(&f, x, y) != bg {
                    outside_ink += 1;
                }
            }
        }
        assert_eq!(outside_ink, 0, "{w}x{h}: text drawn outside the safe text block");
        // And there is text inside.
        let ink = f.bytes.as_chunks::<4>().0.iter().filter(|p| p[0] < 100).count();
        assert!(ink > 1000, "{w}x{h}: expected visible text, got {ink} dark pixels");
        if let Some(t) = &scene.text {
            assert!(t.pages >= 1);
        }
    }
}

#[test]
fn long_range_pages_and_every_page_fits() {
    let theme = Theme::classic_dark();
    let verses: Vec<LiveVerse> = (9..=14).map(|v| verse(17, 8, v, ESTHER_8_9, None)).collect();
    let content = scripture(verses, None);
    let p = Pagination::compute(&content, &theme, 1920, 1080, &RuneMeasurer).unwrap();
    assert!(p.pages() >= 2, "six long verses need paging, got {}", p.pages());
    let mut stage = Stage::new(1920, 1080, None).unwrap();
    let theme = Arc::new(theme);
    let st = state(content, true, false);
    for page in 0..p.pages() {
        let scene = Arc::new(ProgramScene::derive(&st, &theme, &LookSpec::opaque(1920, 1080), Some(&p), page));
        let l = layout(&scene, &RuneMeasurer);
        assert!(l.primary.as_ref().unwrap().fits, "page {page} must fit");
        let size = l.primary.unwrap().style.size;
        assert!(size >= 72.0 * 0.6 - 0.01, "page {page} shrank below the minimum: {size}");
        stage.render(scene).unwrap();
    }
    // Page text covers the whole range exactly once.
    let words: usize = p.primary.iter().map(|pg| pg.text.split_ascii_whitespace().count()).sum();
    let expected = 6 * ESTHER_8_9.split_ascii_whitespace().count();
    assert_eq!(words, expected);
}

#[test]
fn dual_language_with_combining_marks_renders() {
    let mut stage = Stage::new(1920, 1080, None).unwrap();
    let st = state(
        scripture(vec![verse(1, 1, 1, "In the beginning God created the heaven and the earth.", Some(GEN_1_1_YOR))], Some("YOR")),
        true,
        false,
    );
    let (scene, f) = render(&mut stage, &st, Theme::classic_dark(), LookSpec::opaque(1920, 1080));
    let l = layout(&scene, &RuneMeasurer);
    let (p, s) = (l.primary.unwrap(), l.secondary.unwrap());
    assert!(p.fits && s.fits);
    assert!(p.rect.bottom() < s.rect.y);
    // White text in both regions.
    let white_in = |r: rhema_program::Rect| {
        let mut n = 0;
        for y in r.y as u32..(r.y + r.h) as u32 {
            for x in r.x as u32..(r.x + r.w) as u32 {
                let q = px(&f, x, y);
                if q[0] > 200 && q[1] > 200 && q[2] > 200 {
                    n += 1;
                }
            }
        }
        n
    };
    assert!(white_in(p.rect) > 500);
    assert!(white_in(s.rect) > 500, "Yoruba line drew");
    // Primary without any secondary falls back to the single-language layout.
    let st1 = state(scripture(vec![verse(1, 1, 1, "In the beginning God created the heaven and the earth.", None)], Some("YOR")), true, false);
    let scene1 = ProgramScene::compose(&st1, &Arc::new(Theme::classic_dark()), &LookSpec::opaque(1920, 1080), 0, &RuneMeasurer);
    assert!(scene1.text.as_ref().unwrap().secondary.is_none(), "primary never waits for a missing secondary");
}

#[test]
fn lower_third_keys_over_transparency() {
    let mut stage = Stage::new(1920, 1080, None).unwrap();
    let st = state(scripture(vec![verse(19, 23, 1, "The LORD is my shepherd; I shall not want.", None)], None), true, false);
    let (scene, f) = render(&mut stage, &st, Theme::lower_thirds(), LookSpec::keyed(1920, 1080));
    assert!(corners(&f).iter().all(|p| *p == [0, 0, 0, 0]), "keyed frame corners are transparent");
    let l = layout(&scene, &RuneMeasurer);
    let (plate, _) = l.plate.unwrap();
    // A pixel inside the plate's padding is the plate colour with its alpha (straight).
    let q = px(&f, (plate.x + 8.0) as u32, (plate.y + plate.h / 2.0) as u32);
    assert_eq!(q[3], 0xd9, "plate alpha survives readback straight: {q:?}");
    let _ = Rgba::BLACK;
}

#[test]
fn probe_stamp_round_trips() {
    // Heights where a block is not a whole number of pixels used to decode the wrong block for
    // the high bits (the decoder truncated the block size before multiplying).
    for (w, h) in [(1280u32, 720u32), (854, 480), (640, 360), (1366, 768), (1920, 1080)] {
        let mut stage = Stage::new(w, h, None).unwrap();
        for v in [0u16, 1, 0xBEEF, 0xFFFF, 0x8000, 0x5555, 0xAAAA] {
            let mut scene = ProgramScene::compose(&state(LiveContent::Cleared(ClearMode::Black), true, false), &Arc::new(Theme::classic_dark()), &LookSpec::opaque(w, h), 0, &RuneMeasurer);
            scene.stamp = Some(v);
            let f = stage.render(Arc::new(scene)).unwrap();
            assert_eq!(decode_stamp(&f.bytes, w as usize * 4, h), Some(v), "{w}x{h} stamp {v:#06x}");
        }
    }
}

/// Counts the text handed to Rune's shaper.
struct CountingRune(std::cell::Cell<usize>);

impl rhema_program::Measurer for CountingRune {
    fn measure(&self, text: &str, marks: &[std::ops::Range<usize>], style: &rhema_program::Resolved, max_width: f32) -> (f32, f32) {
        self.0.set(self.0.get() + text.len());
        RuneMeasurer.measure(text, marks, style, max_width)
    }
    fn lines(&self, text: &str, style: &rhema_program::Resolved, max_width: f32) -> usize {
        self.0.set(self.0.get() + text.len());
        RuneMeasurer.lines(text, style, max_width)
    }
}

/// Paging runs on the compositor thread: while it runs, a Clear or Black for every output waits.
/// A whole chapter used to take 20 s (release) because every word re-shaped the rest of the
/// text; with real shaping the wrap model must hold, so the work stays a few passes over it.
#[test]
fn paging_a_whole_chapter_is_cheap_with_real_shaping() {
    let theme = Theme::classic_dark();
    let verses: Vec<LiveVerse> = (1..=176).map(|v| verse(19, 119, v, "Blessed are the undefiled in the way, who walk in the law of the LORD.", None)).collect();
    let content = scripture(verses, None);
    let m = CountingRune(std::cell::Cell::new(0));
    let p = Pagination::compute(&content, &theme, 1920, 1080, &m).unwrap();
    let total: usize = p.primary.iter().map(|pg| pg.text.len()).sum();
    assert!(p.pages() >= 8, "a chapter needs many pages, got {}", p.pages());
    assert!(m.0.get() <= 10 * total, "shaped {} bytes to page {total} bytes", m.0.get());
    let words: usize = p.primary.iter().map(|pg| pg.text.split_ascii_whitespace().count()).sum();
    assert_eq!(words, 176 * 15, "every word exactly once");
    // Every page still fits at or above the theme minimum on the output it was paged for.
    let theme = Arc::new(theme);
    let st = state(content, true, false);
    for page in 0..p.pages() {
        let scene = ProgramScene::derive(&st, &theme, &LookSpec::opaque(1920, 1080), Some(&p), page);
        let l = layout(&scene, &RuneMeasurer);
        let b = l.primary.unwrap();
        assert!(b.fits, "page {page} must fit");
        // (Sizes are searched on a half-pixel grid, so a page that just fits at 43.2 shows at 43.)
        assert!(b.style.size >= 72.0 * 0.6 - 0.5, "page {page} shrank below the minimum: {}", b.style.size);
    }
}

/// A font a theme names must really be there: a missing one silently falls back to the sans.
#[test]
fn bundled_fonts_draw_as_themselves() {
    let mut stage = Stage::new(960, 540, None).unwrap();
    let st = state(scripture(vec![verse(1, 1, 1, GEN_1_1_YOR, None)], None), true, false);
    let mut frames = Vec::new();
    for family in [None, Some("Inter"), Some("Newsreader"), Some("Instrument Sans")] {
        let mut t = Theme::modern_light();
        t.primary.family = family.map(Into::into);
        frames.push(render(&mut stage, &st, t, LookSpec::opaque(960, 540)).1.bytes);
    }
    assert!(frames[0] == frames[1], "a theme that names no font uses Inter");
    assert!(frames[0] != frames[2] && frames[0] != frames[3] && frames[2] != frames[3], "each bundled font draws as itself");
}

/// Esther 8:9 fits a full screen in one go, but only fits a lower third at a size nobody can
/// read. The lower third must split it, with every word shown once and never smaller than the theme allows.
#[test]
fn the_longest_verse_splits_for_a_lower_third_beside_a_full_screen() {
    let content = scripture(vec![verse(17, 8, 9, ESTHER_8_9, None)], None);
    let (main, lower) = (Theme::classic_dark(), Theme::lower_thirds());
    let m = RuneMeasurer;
    assert_eq!(Pagination::compute(&content, &main, 1920, 1080, &m).unwrap().pages(), 1);
    let parts = Pagination::compute(&content, &lower, 1920, 1080, &m).unwrap();
    assert!((2..=3).contains(&parts.pages()), "{} parts", parts.pages());
    let words: Vec<&str> = parts.primary.iter().flat_map(|p| p.text.split_whitespace()).collect();
    assert_eq!(words, ESTHER_8_9.split_whitespace().collect::<Vec<_>>());

    let smallest = lower.primary.size * lower.min_font_pct;
    let st = state(content, true, false);
    let lower = Arc::new(lower);
    for page in 0..parts.pages() {
        let scene = ProgramScene::derive(&st, &lower, &LookSpec::keyed(1920, 1080), Some(&parts), page);
        let body = layout::layout(&scene, &m).primary.unwrap();
        assert!(body.fits && body.style.size >= smallest, "part {page} at {}", body.style.size);
    }
}

/// The reference sits in a box of its own above the text box's left edge, hugging its text, and
/// never touches or leaves the safe area however long it is.
#[test]
fn lower_thirds_puts_the_reference_in_its_own_box() {
    let mut stage = Stage::new(1920, 1080, None).unwrap();
    let mut widths = Vec::new();
    for (book, chapter, v) in [(43, 3, 16), (22, 8, 6)] {
        let st = state(scripture(vec![verse(book, chapter, v, "For God so loved the world.", None)], None), true, false);
        let (scene, f) = render(&mut stage, &st, Theme::lower_thirds(), LookSpec::keyed(1920, 1080));
        let l = layout(&scene, &RuneMeasurer);
        let ((tag, style), (plate, _)) = (l.reference_plate.unwrap(), l.plate.unwrap());
        assert!(tag.bottom() < plate.y && (tag.x - plate.x).abs() < 0.5, "{tag:?} {plate:?}");
        assert!(tag.w < plate.w / 2.0 && l.geometry.safe.contains(&tag) && l.geometry.safe.contains(&plate));
        assert!(tag.contains(&l.reference.unwrap().rect));
        let q = px(&f, (tag.x + 8.0) as u32, (tag.y + tag.h / 2.0) as u32);
        assert_eq!(q, style.color.0, "the box is drawn");
        widths.push(tag.w);
    }
    assert!(widths[1] > widths[0], "it grows with a longer reference: {widths:?}");
}

#[test]
fn far_more_stages_than_metal_has_timers_can_be_open_at_once() {
    let mut open: Vec<Stage> = Vec::new();
    for _ in 0..48 {
        let gpu = open.first().map(Stage::gpu);
        open.push(Stage::new(64, 36, gpu).unwrap());
    }
    let last = open.last_mut().unwrap();
    let st = state(LiveContent::Cleared(ClearMode::Background), true, false);
    let (_, f) = render(last, &st, Theme::modern_light(), LookSpec::opaque(64, 36));
    assert_eq!(corners(&f)[0], [0xf4, 0xf2, 0xee, 255]);
}
