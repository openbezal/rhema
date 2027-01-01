//! Sample content for checking a theme (OUT-83), and the scenes it makes. The text goes through
//! the same paging and layout as a verse on air.

use std::sync::Arc;

use rhema_core::{ClearMode, Live, LiveContent, LiveVerse, Passage, PassageRef, PresentRev, ProgramState, TranslationCode};
use rhema_program::theme::Background;
use rhema_program::{BackgroundImage, LookSpec, Pagination, ProgramScene, RuneMeasurer, Theme};
use rune::Pixels;

/// The frame a theme is designed on. Theme lengths are pixels on it.
pub const FRAME: (f32, f32) = (1920.0, 1080.0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sample {
    #[default]
    Short,
    Long,
    Two,
    Yoruba,
    Empty,
}

const PSALM_23_1: &str = "The LORD is my shepherd; I shall not want.";
const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";
const JOHN_3_16: &str = "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life.";
/// Reina-Valera 1909, public domain.
const JOHN_3_16_RVR: &str = "Porque de tal manera amó Dios al mundo, que ha dado á su Hijo unigénito, para que todo aquel que en él cree, no se pierda, mas tenga vida eterna.";
const GENESIS_1_1_YOR: &str = "Ní àtètèkọ́ṣe Ọlọ́run dá àwọn ọ̀run àti ayé.";

impl Sample {
    pub const ALL: [Sample; 5] = [Sample::Short, Sample::Long, Sample::Two, Sample::Yoruba, Sample::Empty];

    pub fn label(self) -> &'static str {
        match self {
            Sample::Short => "Short verse",
            Sample::Long => "Long verse",
            Sample::Two => "Two languages",
            Sample::Yoruba => "Yoruba accents",
            Sample::Empty => "Cleared",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Sample::Short => "short",
            Sample::Long => "long",
            Sample::Two => "two",
            Sample::Yoruba => "yoruba",
            Sample::Empty => "empty",
        }
    }
    pub fn dual(self) -> bool {
        self == Sample::Two
    }

    fn content(self) -> LiveContent {
        let (book, chapter, verse, code, text, second) = match self {
            Sample::Short => (19, 23, 1, "KJV", PSALM_23_1, None),
            Sample::Long => (17, 8, 9, "KJV", ESTHER_8_9, None),
            Sample::Two => (43, 3, 16, "KJV", JOHN_3_16, Some(("RVR", JOHN_3_16_RVR))),
            Sample::Yoruba => (1, 1, 1, "YOR", GENESIS_1_1_YOR, None),
            Sample::Empty => return LiveContent::Cleared(ClearMode::Transparent),
        };
        let (Some(verse), Ok(primary)) = (PassageRef::new(book, chapter, verse), TranslationCode::new(code)) else {
            return LiveContent::Cleared(ClearMode::Transparent);
        };
        LiveContent::Scripture {
            passage: Passage::verse(verse),
            book: None,
            primary,
            secondary: second.and_then(|(c, _)| TranslationCode::new(c).ok()),
            verses: vec![LiveVerse { verse, primary: text.into(), secondary: second.map(|(_, t)| t.into()) }],
        }
    }

    /// The name under its picture, which only shows the first part of a verse that splits.
    pub fn caption(self, theme: &Arc<Theme>) -> String {
        let parts = if matches!(self, Sample::Long | Sample::Two) { self.scene(theme, 0, None).1 } else { 1 };
        if parts > 1 { format!("{} · {parts} parts", self.label()) } else { self.label().to_owned() }
    }

    /// What `theme` shows for this sample, and into how many pages it splits.
    pub fn scene(self, theme: &Arc<Theme>, page: usize, image: Option<Pixels>) -> (ProgramScene, usize) {
        let content = self.content();
        let (w, h) = (FRAME.0 as u32, FRAME.1 as u32);
        let pages = Pagination::compute(&content, theme, w, h, &RuneMeasurer);
        let state = ProgramState { live: Live { rev: PresentRev(1), content, by_operator: true }, on_air: true, black: false, desk: rhema_core::Desk::Bible, other: None };
        // A see-through theme is for a keyed output, where Clear shows nothing at all.
        let look = if matches!(theme.background, Background::Transparent) { LookSpec::keyed(w, h) } else { LookSpec::opaque(w, h) };
        let mut scene = ProgramScene::derive(&state, theme, &look, pages.as_ref(), page);
        if let (Some(asset), Some(pixels)) = (theme.background.asset(), image) {
            scene.image = Some(BackgroundImage { asset: asset.to_owned(), pixels, step: 0 });
        }
        (scene, pages.map_or(1, |p| p.pages()))
    }
}
