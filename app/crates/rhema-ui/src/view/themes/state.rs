//! What the Themes screen holds: which page is open, the draft being edited and its history.
//! A draft lives only here. Nothing outside this folder reads it (OUT-80).

use std::rc::Rc;
use std::sync::Arc;

use rhema_program::theme::{Background, Plate, Rgba, TextOutline, TextOverride, TextShadow, TextSpec};
use rhema_program::{FreeBoxes, Theme};
use rune::TextEdit;

use super::place::{Grip, Guide, Part};
use super::sample::Sample;
use crate::Product;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Closed,
    Gallery,
    Builder,
}

/// An output and the theme it draws with, as the output service reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputUse {
    pub output: String,
    pub theme_id: String,
}

/// Where the operator was going when unsaved edits stopped them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Gallery,
    Desk(Product),
    Settings,
    CloseWindow,
    Quit,
}

/// A question that must be answered first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Unsaved edits: discard, save or stay (OUT-84).
    Leave(Then),
    /// Delete a theme; outputs using it move to `to` (OUT-77).
    Delete { id: String, to: String },
}

/// An open popover.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    New,
    Font(TextPart),
    /// The colour being picked. Hue, saturation and value are kept so the hue survives grey.
    Color { target: ColorField, hsv: [f32; 3] },
}

pub struct Rename {
    pub id: String,
    pub edit: TextEdit,
}

#[derive(Default)]
pub struct ThemesState {
    pub page: Page,
    /// The theme shown large in the gallery.
    pub selected: Option<String>,
    pub builder: Option<Builder>,
    pub ask: Option<Ask>,
    pub menu: Option<Menu>,
    pub rename: Option<Rename>,
    /// Themes used by outputs other than the main one.
    pub output_uses: Vec<OutputUse>,
    /// Theme files being read or written.
    pub(super) slow: Vec<Slow>,
    /// Why the video on the builder's canvas is not playing.
    pub(super) video_problem: Option<String>,
    /// The main output's theme just before the library changes: its name may be gone after.
    pub(super) main_before: Option<String>,
}

impl ThemesState {
    pub fn is_open(&self) -> bool {
        self.page != Page::Closed
    }
}

/// A job on another thread.
pub struct Waiting<T>(pub(super) std::sync::mpsc::Receiver<Result<T, String>>);
impl<T> Waiting<T> {
    pub(super) fn done(&self) -> Option<Result<T, String>> {
        use std::sync::mpsc::TryRecvError;
        match self.0.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Something went wrong with that file. Try again.".into())),
        }
    }
}

pub enum Slow {
    Import(Waiting<Theme>),
    Export(Waiting<()>),
}

/// The text elements that share one set of controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextPart {
    Reference,
    Verse,
    Second,
}

impl TextPart {
    pub fn key(self) -> &'static str {
        match self {
            TextPart::Reference => "reference",
            TextPart::Verse => "verse",
            TextPart::Second => "second",
        }
    }
    pub fn get(self, t: &Theme) -> TextSpec {
        match self {
            TextPart::Reference => t.reference.clone(),
            TextPart::Verse => t.primary.clone(),
            TextPart::Second => t.secondary_spec(),
        }
    }
    /// Change this element's style. The second language keeps following the verse in everything
    /// but what was changed (OUT-10).
    pub fn edit(self, t: &mut Theme, f: impl FnOnce(&mut TextSpec)) {
        match self {
            TextPart::Reference => f(&mut t.reference),
            TextPart::Verse => f(&mut t.primary),
            TextPart::Second => {
                let was = t.secondary_spec();
                let mut now = was.clone();
                f(&mut now);
                override_changes(&mut t.secondary, &was, now);
            }
        }
    }
}

fn override_changes(o: &mut TextOverride, was: &TextSpec, now: TextSpec) {
    macro_rules! field {
        ($($f:ident),*) => { $(if now.$f != was.$f { o.$f = Some(now.$f); })* };
    }
    field!(family, size, weight, italic, line_height, tracking, color, align, valign, shadow, outline, uppercase);
}

/// Every colour a theme has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorField {
    Background,
    Stop(usize),
    ImageTint,
    ImageFallback,
    TextBox,
    ReferenceBox,
    Text(TextPart),
    Shadow(TextPart),
    Outline(TextPart),
    VerseNumbers,
}

impl ColorField {
    pub fn key(self) -> String {
        match self {
            ColorField::Background => "color-background".into(),
            ColorField::Stop(i) => format!("color-stop-{i}"),
            ColorField::ImageTint => "color-tint".into(),
            ColorField::ImageFallback => "color-fallback".into(),
            ColorField::TextBox => "color-text-box".into(),
            ColorField::ReferenceBox => "color-reference-box".into(),
            ColorField::Text(p) => format!("color-{}", p.key()),
            ColorField::Shadow(p) => format!("color-{}-shadow", p.key()),
            ColorField::Outline(p) => format!("color-{}-outline", p.key()),
            ColorField::VerseNumbers => "color-numbers".into(),
        }
    }

    pub fn get(self, t: &Theme) -> Option<Rgba> {
        match self {
            ColorField::Background => match &t.background {
                Background::Solid { color } => Some(*color),
                _ => None,
            },
            ColorField::Stop(i) => stops(&t.background)?.get(i).map(|s| s.1),
            ColorField::ImageTint => t.background.media()?.tint,
            ColorField::ImageFallback => t.background.media().map(|m| m.fallback),
            ColorField::TextBox => t.plate.map(|p| p.color),
            ColorField::ReferenceBox => t.reference_plate.map(|p| p.color),
            ColorField::Text(p) => Some(p.get(t).color),
            ColorField::Shadow(p) => p.get(t).shadow.map(|s| s.color),
            ColorField::Outline(p) => p.get(t).outline.map(|o| o.color),
            ColorField::VerseNumbers => t.verse_numbers.color,
        }
    }

    pub fn set(self, t: &mut Theme, c: Rgba) {
        match self {
            ColorField::Background => {
                if let Background::Solid { color } = &mut t.background {
                    *color = c;
                }
            }
            ColorField::Stop(i) => {
                if let Some(s) = stops_mut(&mut t.background).and_then(|s| s.get_mut(i)) {
                    s.1 = c;
                }
            }
            ColorField::ImageTint => {
                if let Some(m) = t.background.media_mut() {
                    *m.tint = Some(c);
                }
            }
            ColorField::ImageFallback => {
                if let Some(m) = t.background.media_mut() {
                    *m.fallback = c;
                }
            }
            ColorField::TextBox => {
                if let Some(p) = &mut t.plate {
                    p.color = c;
                }
            }
            ColorField::ReferenceBox => {
                if let Some(p) = &mut t.reference_plate {
                    p.color = c;
                }
            }
            ColorField::Text(p) => p.edit(t, |s| s.color = c),
            ColorField::Shadow(p) => p.edit(t, |s| {
                if let Some(sh) = &mut s.shadow {
                    sh.color = c;
                }
            }),
            ColorField::Outline(p) => p.edit(t, |s| {
                if let Some(o) = &mut s.outline {
                    o.color = c;
                }
            }),
            ColorField::VerseNumbers => t.verse_numbers.color = Some(c),
        }
    }
}

pub fn stops(b: &Background) -> Option<&Vec<(f32, Rgba)>> {
    match b {
        Background::Linear { stops, .. } | Background::Radial { stops } => Some(stops),
        _ => None,
    }
}

pub fn stops_mut(b: &mut Background) -> Option<&mut Vec<(f32, Rgba)>> {
    match b {
        Background::Linear { stops, .. } | Background::Radial { stops } => Some(stops),
        _ => None,
    }
}

pub fn default_shadow() -> TextShadow {
    TextShadow { dx: 0.0, dy: 2.0, blur: 8.0, color: Rgba([0, 0, 0, 0x99]) }
}
pub fn default_outline() -> TextOutline {
    TextOutline { width: 2.0, color: Rgba::BLACK }
}
pub fn default_plate() -> Plate {
    Plate { color: Rgba([0x0b, 0x0f, 0x1f, 0xd9]), radius: 16.0, padding: 40.0 }
}

pub fn default_reference_plate() -> Plate {
    Plate { padding: 20.0, radius: 12.0, ..default_plate() }
}

/// What finishing a typed value does to the draft.
pub type Typed = Rc<dyn Fn(&mut Theme, &str)>;

/// A value being typed, and what it does to the draft when finished.
pub struct FieldEdit {
    pub id: String,
    pub edit: TextEdit,
    pub commit: Typed,
}

/// An element being dragged on the canvas.
#[derive(Clone, Debug)]
pub struct CanvasDrag {
    pub part: Part,
    pub grip: Grip,
    pub start: FreeBoxes,
    /// Past the small distance that tells a drag from a click.
    pub moving: bool,
}

const HISTORY: usize = 200;

/// The theme being edited.
pub struct Builder {
    /// The draft as it was opened or last saved.
    base: Theme,
    draft: Arc<Theme>,
    /// Not kept anywhere yet: a new theme.
    pub is_new: bool,
    /// The built-in this is a copy of; outputs using it move to the copy on Save (OUT-77).
    pub copy_of: Option<String>,
    pub name: TextEdit,
    undo: Vec<Arc<Theme>>,
    redo: Vec<Arc<Theme>>,
    /// The control whose edits are being gathered into one undo step.
    group: Option<String>,
    /// Counts every change of the draft, so pictures know when to redraw.
    pub version: u64,
    pub part: Part,
    pub sample: Sample,
    pub page: usize,
    /// Canvas width over the frame's, or fitted to the window.
    pub zoom: Option<f32>,
    pub pan: [f32; 2],
    pub snap: bool,
    pub show_safe: bool,
    pub guides: Vec<Guide>,
    pub drag: Option<CanvasDrag>,
    pub field: Option<FieldEdit>,
    /// A video being checked and copied. Leaving the builder forgets it.
    pub(super) copying: Option<Waiting<super::ChosenVideo>>,
}

impl Builder {
    pub fn new(theme: Theme, is_new: bool, copy_of: Option<String>) -> Builder {
        Builder {
            copying: None,
            name: TextEdit::new(&theme.name),
            base: theme.clone(),
            draft: Arc::new(theme),
            is_new,
            copy_of,
            undo: Vec::new(),
            redo: Vec::new(),
            group: None,
            version: 0,
            part: Part::Verse,
            sample: Sample::Short,
            page: 0,
            zoom: None,
            pan: [0.0; 2],
            snap: true,
            show_safe: false,
            guides: Vec::new(),
            drag: None,
            field: None,
        }
    }

    pub fn draft(&self) -> &Arc<Theme> {
        &self.draft
    }

    /// The draft with its name as typed: what Save keeps.
    pub fn to_save(&self) -> Theme {
        Theme { name: self.name.text.trim().to_owned(), ..(*self.draft).clone() }
    }

    pub fn is_dirty(&self) -> bool {
        *self.draft != self.base || self.name.text.trim() != self.base.name
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Change the draft. Consecutive edits with the same `group` (a slider being dragged) are
    /// one undo step until [`end_group`](Self::end_group); an empty group is always its own.
    pub fn edit(&mut self, group: &str, f: impl FnOnce(&mut Theme)) {
        let mut next = (*self.draft).clone();
        f(&mut next);
        let next = next.sanitized();
        if next == *self.draft {
            return;
        }
        if group.is_empty() || self.group.as_deref() != Some(group) {
            if self.undo.len() == HISTORY {
                self.undo.remove(0);
            }
            self.undo.push(self.draft.clone());
        }
        self.group = (!group.is_empty()).then(|| group.to_owned());
        self.redo.clear();
        self.draft = Arc::new(next);
        self.version += 1;
    }

    pub fn end_group(&mut self) {
        self.group = None;
    }

    pub fn undo(&mut self) {
        if let Some(t) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.draft, t));
            self.jumped();
        }
    }
    pub fn redo(&mut self) {
        if let Some(t) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.draft, t));
            self.jumped();
        }
    }
    fn jumped(&mut self) {
        self.group = None;
        self.drag = None;
        self.field = None;
        self.guides.clear();
        self.version += 1;
    }

    /// Continue from `kept`, the revision Save just made. History stays, so an edit can still
    /// be undone after saving.
    pub fn saved(&mut self, kept: &Theme) {
        let mark = |t: &mut Arc<Theme>| {
            let t = Arc::make_mut(t);
            t.id = kept.id.clone();
            t.rev = kept.rev;
            t.name = kept.name.clone();
            t.builtin = false;
        };
        self.undo.iter_mut().chain(&mut self.redo).for_each(mark);
        self.base = kept.clone();
        self.draft = Arc::new(kept.clone());
        self.name = TextEdit::new(&kept.name);
        self.is_new = false;
        self.copy_of = None;
        self.group = None;
        self.version += 1;
    }

    /// Back to what was opened or last saved.
    pub fn discard(&mut self) {
        let name = self.base.name.clone();
        let base = self.base.clone();
        self.edit("", |t| *t = base);
        self.name = TextEdit::new(&name);
        self.end_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builder() -> Builder {
        Builder::new(Theme { id: "own".into(), builtin: false, ..Theme::classic_dark() }, false, None)
    }

    #[test]
    fn one_drag_of_a_slider_is_one_undo_step() {
        let mut b = builder();
        for v in [73.0, 80.0, 90.0] {
            b.edit("size", |t| t.primary.size = v);
        }
        b.end_group();
        b.edit("size", |t| t.primary.size = 100.0);
        b.undo();
        assert_eq!(b.draft().primary.size, 90.0);
        b.undo();
        assert_eq!(b.draft().primary.size, 72.0);
        assert!(!b.is_dirty() && !b.can_undo());
        b.redo();
        b.redo();
        assert_eq!(b.draft().primary.size, 100.0);
        assert!(!b.can_redo());
        b.undo();
        b.edit("", |t| t.primary.italic = true);
        assert!(!b.can_redo(), "a new edit drops what was undone");
    }

    #[test]
    fn an_edit_that_changes_nothing_is_not_a_step() {
        let mut b = builder();
        b.edit("", |t| t.primary.size = 72.0);
        assert!(!b.can_undo() && !b.is_dirty());
        b.edit("", |t| t.primary.size = f32::NAN);
        assert!(b.draft().primary.size.is_finite());
    }

    #[test]
    fn discard_goes_back_and_can_itself_be_undone() {
        let mut b = builder();
        b.edit("", |t| t.primary.size = 50.0);
        b.name = TextEdit::new("Other");
        b.discard();
        assert!(!b.is_dirty());
        b.undo();
        assert_eq!(b.draft().primary.size, 50.0);
    }

    #[test]
    fn the_second_language_only_overrides_what_was_changed() {
        let mut b = builder();
        b.edit("", |t| TextPart::Second.edit(t, |s| s.size = 40.0));
        b.edit("", |t| t.primary.weight = 700.0);
        let s = TextPart::Second.get(b.draft());
        assert_eq!((s.size, s.weight), (40.0, 700.0));
    }
}
