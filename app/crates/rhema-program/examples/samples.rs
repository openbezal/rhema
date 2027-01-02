//! Render sample program frames to PNG for visual review:
//! `cargo run -p rhema-program --example samples -- <out-dir> [themes.json]`.

use std::sync::Arc;

use rhema_core::{ClearMode, CueKey, Live, LiveContent, LiveVerse, Passage, PassageRef, PresentRev, ProgramState, SongCue, TranslationCode};
use rhema_program::{LookSpec, Pagination, ProgramScene, RuneMeasurer, Stage, Theme};

const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";

fn content(verses: &[(u8, u16, u16, &str, Option<&str>)], secondary: Option<&str>) -> LiveContent {
    let vs: Vec<LiveVerse> = verses
        .iter()
        .map(|(b, c, v, t, s)| LiveVerse { verse: PassageRef::new(*b, *c, *v).unwrap(), primary: (*t).into(), secondary: s.map(Into::into) })
        .collect();
    let first = vs[0].verse;
    LiveContent::Scripture {
        passage: Passage::range(first, vs.last().unwrap().verse.verse).unwrap(),
        book: None,
        primary: TranslationCode::new("KJV").unwrap(),
        secondary: secondary.map(|c| TranslationCode::new(c).unwrap()),
        verses: vs,
    }
}

fn song(words: &str, caption: Option<&str>) -> LiveContent {
    LiveContent::Song(Arc::new(SongCue {
        key: CueKey("1".into()),
        item: 0,
        chip: 1,
        title: "Sample song".into(),
        group: "Verse 1".into(),
        words: words.into(),
        caption: caption.map(Into::into),
        number: 1,
        total: 1,
        sung: true,
    }))
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "program-samples".into()));
    std::fs::create_dir_all(&out).unwrap();
    let samples: Vec<(&str, LiveContent)> = vec![
        ("short", content(&[(43, 3, 16, "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life.", None)], None)),
        ("esther", content(&[(17, 8, 9, ESTHER_8_9, None)], None)),
        (
            "range",
            content(
                &[
                    (19, 23, 1, "The LORD is my shepherd; I shall not want.", None),
                    (19, 23, 2, "He maketh me to lie down in green pastures: he leadeth me beside the still waters.", None),
                    (19, 23, 3, "He restoreth my soul: he leadeth me in the paths of righteousness for his name's sake.", None),
                ],
                None,
            ),
        ),
        ("dual", content(&[(1, 1, 1, "In the beginning God created the heaven and the earth.", Some("Ní àtètèkọ́ṣe Ọlọ́run dá àwọn ọ̀run àti ayé."))], Some("YOR"))),
        ("song", song("We lift our voices in the morning light\nYour mercy meets us here", None)),
        ("song-caption", song("We lift our voices in the morning light\nYour mercy meets us here", Some("Sung twice"))),
        ("song-blank", song("", None)),
        ("cleared", LiveContent::Cleared(ClearMode::Background)),
    ];
    let mut stage = Stage::new(1920, 1080, None).unwrap();
    let own = std::env::args().nth(2).map(|f| serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap());
    for theme in own.unwrap_or_else(Theme::builtins) {
        let theme = Arc::new(theme);
        let look = LookSpec { keyed: theme.id == rhema_program::theme::LOWER_THIRDS, ..LookSpec::opaque(1920, 1080) };
        for (name, c) in &samples {
            let st = ProgramState { live: Live { rev: PresentRev(1), content: c.clone(), by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
            let pages = Pagination::compute(c, &theme, 1920, 1080, &RuneMeasurer);
            let n = pages.as_ref().map_or(1, Pagination::pages);
            for page in 0..n {
                let scene = ProgramScene::derive(&st, &theme, &look, pages.as_ref(), page);
                let f = stage.render(Arc::new(scene)).unwrap();
                let png = rune::encode_png_rgba8(f.width, f.height, &f.bytes).unwrap();
                let file = out.join(format!("{}-{name}-p{}.png", theme.id.trim_start_matches("builtin."), page + 1));
                std::fs::write(&file, png).unwrap();
                println!("{}", file.display());
            }
        }
    }
}
