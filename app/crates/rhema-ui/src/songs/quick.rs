//! Quick text: a few words for the screen that are not a song (SONG-90).

use rhema_songs::model::{EntryId, QuickText, Template, TemplateId};
use rune::{TextEdit, Tx};

use super::{Mode, SongRequest, ask, first_line, may_leave, running};
use crate::AppState;

pub const TEXT_KEY: &str = "quick-words";

/// What is typed. It is kept while the operator looks at something else.
#[derive(Default)]
pub struct Quick {
    pub words: TextEdit,
    pub caption: TextEdit,
}

impl Quick {
    fn text(&self) -> Option<QuickText> {
        let words = self.words.text.trim().to_owned();
        let caption = Some(self.caption.text.trim().to_owned()).filter(|c| !c.is_empty());
        (!words.is_empty()).then_some(QuickText { words, caption })
    }
}

fn typed(s: &mut AppState) -> Option<QuickText> {
    let text = s.songs.quick.text();
    if text.is_none() {
        s.toast("Type the words first");
    }
    text
}

pub fn open_quick(s: &mut AppState, tx: &mut Tx) {
    if may_leave(s) {
        s.songs.menu = None;
        s.songs.mode = Mode::Text;
        tx.focus(TEXT_KEY, true);
    }
}

pub fn use_template(s: &mut AppState, t: &Template) {
    s.songs.quick = Quick { words: TextEdit::new(t.text.words.clone()), caption: TextEdit::new(t.text.caption.clone().unwrap_or_default()) };
}

/// The text by itself, like a song opened from the list. Nothing goes on screen yet.
pub fn preview_quick(s: &mut AppState) {
    let Some(text) = typed(s) else { return };
    s.songs.open = None;
    s.songs.text = Some((EntryId::new(), text));
    s.songs.mode = Mode::Show;
    running::rebuild(s, Some(0));
}

pub fn add_quick(s: &mut AppState) {
    if let Some(text) = typed(s) {
        ask(s, SongRequest::AddText(text));
    }
}

pub fn keep_template(s: &mut AppState) {
    if let Some(text) = typed(s) {
        ask(s, SongRequest::KeepTemplate(first_line(&text.words), text));
    }
}

pub fn forget_template(s: &mut AppState, id: TemplateId) {
    ask(s, SongRequest::ForgetTemplate(id));
}
