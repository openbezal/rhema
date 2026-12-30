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
        primary: TranslationCode::new("KJV").unwrap(),
        secondary: secondary.map(|c| TranslationCode::new(c).unwrap()),
        verses,
    }
}

fn state(content: LiveContent, on_air: bool, black: bool) -> ProgramState {
    ProgramState { live: Live { rev: PresentRev(1), content, by_operator: true }, on_air, black }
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
    let mut stage = Stage::new(1280, 720, None).unwrap();
    for v in [0u16, 1, 0xBEEF, 0xFFFF] {
        let mut scene = ProgramScene::compose(&state(LiveContent::Cleared(ClearMode::Black), true, false), &Arc::new(Theme::classic_dark()), &LookSpec::opaque(1280, 720), 0, &RuneMeasurer);
        scene.stamp = Some(v);
        let f = stage.render(Arc::new(scene)).unwrap();
        assert_eq!(decode_stamp(&f.bytes, 1280 * 4, 720), Some(v));
    }
}
