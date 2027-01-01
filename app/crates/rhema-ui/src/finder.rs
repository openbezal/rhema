//! Search everything (⌘K): verses, songs, settings and everything Rhema can do, from any page.
//!
//! Finding something never puts it on screen: a verse goes to Preview and a song is opened. Only the
//! actions that say so (LIVE, Black, Clear, "Show Preview on screen") change what people see.

use rhema_core::{Action, OperatorVia, Passage, TranslationCode};
use rhema_songs::fold::fold;
use rhema_songs::model::SongId;
use rhema_songs::search::{Query, Shelf};
use rune::{Icon, Key, KeyEvent, TextEdit, Tx};

use crate::keymap::{cmd, shift};
use crate::settings::{self, Section};
use crate::view::themes::{self, Then};
use crate::{AppState, Product, bible, data, dispatch, icons, outputs, setup, songs, toggle_listening, update};

pub const FIELD_KEY: &str = "finder-field";
pub const LIST_KEY: &str = "finder-list";

/// How many of each are listed.
const ACTIONS: usize = 6;
const SONGS: usize = 6;
const VERSES: usize = 5;
const SECTIONS: usize = 4;
/// Fewer letters than this are in almost every verse.
const VERSE_LETTERS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Pages,
    Actions,
    Verses,
    Songs,
    Settings,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Pages => "Pages",
            Group::Actions => "Actions",
            Group::Verses => "Bible",
            Group::Songs => "Songs",
            Group::Settings => "Settings",
        }
    }
}

#[derive(Clone)]
enum Do {
    Act(fn(&mut AppState, &mut Tx)),
    Verse(Passage),
    Chapter(u8, u16),
    Song(SongId),
    Translation(TranslationCode),
    Section(Section),
}

/// One thing found.
#[derive(Clone)]
pub struct Found {
    pub group: Group,
    pub glyph: &'static Icon,
    pub title: String,
    /// What tells it apart: the verse's words, who sings the song.
    pub note: String,
    /// Its own key, or what choosing it does.
    pub hint: &'static str,
    go: Do,
}

#[derive(Default)]
pub struct Finder {
    pub edit: TextEdit,
    pub found: Vec<Found>,
    pub at: usize,
    searched: String,
}

struct Act {
    name: fn(&AppState) -> &'static str,
    /// Other words an operator may look for it by.
    also: &'static str,
    glyph: &'static Icon,
    hint: &'static str,
    /// Whether it does anything now.
    when: fn(&AppState) -> bool,
    go: fn(&mut AppState, &mut Tx),
}

fn always(_: &AppState) -> bool {
    true
}

/// That page is what is being looked at.
fn on_page(s: &AppState, p: Product) -> bool {
    s.ui.product == p && !s.themes.is_open() && !s.outputs.open && !s.ui.settings.is_open()
}

fn on_songs(s: &AppState) -> bool {
    s.ui.product == Product::Songs
}

fn on_bible(s: &AppState) -> bool {
    !on_songs(s)
}

/// Themes, from wherever the operator is. A theme that is not saved is asked about first.
fn open_themes(s: &mut AppState) {
    settings::close(s);
    outputs::close(s);
    if s.themes.is_open() {
        themes::leave(s, Then::Gallery);
    } else {
        themes::open_gallery(s);
    }
}

fn act(s: &mut AppState, a: Action) {
    dispatch(s, a, OperatorVia::Ui);
}

/// The Songs page, for what happens there. False when a theme has to be saved first.
fn songs_page(s: &mut AppState) -> bool {
    show(s, Product::Songs);
    !s.themes.is_open()
}

/// Everywhere there is to go, listed first. A page's first letter is enough to find it.
static PAGES: [Act; 5] = [
    Act { name: |_| "Bible", also: "verses", glyph: &icons::BOOK, hint: "", when: |s| !on_page(s, Product::Bible), go: |s, _| show(s, Product::Bible) },
    Act { name: |_| "Songs", also: "lyrics hymns", glyph: &icons::MUSIC, hint: "", when: |s| !on_page(s, Product::Songs), go: |s, _| show(s, Product::Songs) },
    Act { name: |_| "Outputs", also: "screens projector display ndi omt monitor tv", glyph: &icons::CAST, hint: "O", when: always, go: |s, _| {
        settings::close(s);
        outputs::open(s, None);
    } },
    Act { name: |_| "Themes", also: "background look design font colour color", glyph: &icons::PALETTE, hint: "T", when: always, go: |s, _| open_themes(s) },
    Act { name: |_| "Settings", also: "options preferences", glyph: &icons::GEAR, hint: cmd!(","), when: |s| !s.ui.settings.is_open(), go: |s, _| section(s, s.ui.settings.last) },
];

/// In the order they are listed before anything is typed. What changes the screen is not first.
static ACTS: [Act; 22] = [
    Act {
        name: |s| if s.listening.bar.is_running() { "Stop listening" } else { "Start listening" },
        also: "microphone transcript",
        glyph: &icons::MIC,
        hint: "S",
        when: always,
        go: |s, _| toggle_listening(s, OperatorVia::Ui),
    },
    Act { name: |_| "Find songs online", also: "lyrics singer artist download search", glyph: &icons::SEARCH, hint: "", when: always, go: |s, tx| if songs_page(s) { songs::open_find(s, tx) } },
    Act { name: |_| "New song", also: "add paste words lyrics create", glyph: &icons::PLUS, hint: "", when: always, go: |s, tx| if songs_page(s) { songs::paste_words(s, tx) } },
    Act { name: |_| "Import songs", also: "easyworship propresenter openlp videopsalm files", glyph: &icons::IMPORT, hint: "", when: always, go: |s, _| if songs_page(s) { songs::open_import(s) } },
    Act { name: |_| "New playlist", also: "running order add create", glyph: &icons::PLUS, hint: "", when: always, go: |s, tx| if songs_page(s) { songs::start_naming(s, None, tx) } },
    Act { name: |_| "Quick text", also: "announcement notice message words", glyph: &icons::TEXT, hint: "", when: always, go: |s, tx| if songs_page(s) { songs::open_quick(s, tx) } },
    Act { name: |_| "New theme", also: "create design background", glyph: &icons::PALETTE, hint: "", when: |s| !s.themes.is_open(), go: |s, _| {
        settings::close(s);
        themes::open_gallery(s);
        themes::create(s, false);
    } },
    Act { name: |_| "New lower third", also: "create theme stream", glyph: &icons::PALETTE, hint: "", when: |s| !s.themes.is_open(), go: |s, _| {
        settings::close(s);
        themes::open_gallery(s);
        themes::create(s, true);
    } },
    Act { name: |_| "New session", also: "finish service start", glyph: &icons::NEW, hint: "", when: always, go: |s, _| data::open_new_session(s) },
    Act { name: |_| "Show Preview on screen", also: "present send", glyph: &icons::PLAY, hint: "Enter", when: always, go: |s, _| present_preview(s) },
    Act { name: |_| "Queue Preview", also: "add later", glyph: &icons::PLUS, hint: "Q", when: on_bible, go: |s, _| act(s, Action::QueueAdd) },
    Act { name: |_| "Add the open song to the playlist", also: "queue", glyph: &icons::PLUS, hint: "Q", when: on_songs, go: |s, _| songs::add_open(s) },
    Act { name: |s| if s.core.on_air { "Turn LIVE off" } else { "Turn LIVE on" }, also: "on air go live", glyph: &icons::ON_AIR, hint: "L", when: always, go: |s, _| act(s, Action::LiveToggle) },
    Act { name: |s| if s.core.black { "Turn Black off" } else { "Black" }, also: "blank hide screen", glyph: &icons::HIDE, hint: "B", when: always, go: |s, _| act(s, Action::Black) },
    Act { name: |_| "Clear", also: "remove take off words screen", glyph: &icons::ERASER, hint: "C", when: |s| !s.core.shows_cleared(), go: |s, _| act(s, Action::Clear) },
    Act { name: |_| "Bring the words back", also: "clear undo restore", glyph: &icons::UNDO, hint: "", when: |s| s.core.shows_cleared() && s.core.can_restore(), go: |s, _| act(s, Action::Restore) },
    Act { name: |s| if s.core.auto { "Turn Auto off" } else { "Turn Auto on" }, also: "automatic verses", glyph: &icons::SPARK, hint: shift!("A"), when: on_bible, go: |s, _| act(s, Action::AutoToggle) },
    Act { name: |s| if s.core.follow { "Stop following the reading" } else { "Follow the reading" }, also: "verses", glyph: &icons::SPARK, hint: "F", when: on_bible, go: |s, _| act(s, Action::FollowToggle) },
    Act { name: |s| if s.core.songs.follow { "Stop following the singing" } else { "Follow the singing" }, also: "slides lyrics", glyph: &icons::SPARK, hint: "F", when: on_songs, go: |s, _| act(s, Action::SongFollowToggle) },
    Act { name: |_| "Update Bibles and hymnals", also: "download new look", glyph: &icons::REFRESH, hint: "", when: |s| s.setup.stage != setup::Stage::Off, go: |s, _| {
        section(s, Section::Hymnals);
        setup::update(s);
    } },
    Act { name: |_| "Check for a new Rhema", also: "update version app", glyph: &icons::REFRESH, hint: "", when: |s| s.update.stage != update::Stage::Off, go: |s, _| {
        section(s, Section::About);
        update::look(s);
    } },
    Act { name: |_| "Keyboard shortcuts", also: "keys help", glyph: &icons::KEYBOARD, hint: "?", when: always, go: |s, _| section(s, Section::Shortcuts) },
];

/// Other words for what a section of Settings holds.
fn also(sec: Section) -> &'static str {
    match sec {
        Section::Listening => "microphone language deepgram key volume speech",
        Section::Verses => "paraphrases one click live automatic suggestions",
        Section::Books => "names rename",
        Section::Hymnals => "download update translations",
        Section::Remote => "phone osc http companion stream deck network code",
        Section::Data => "backup sessions reset export folder files",
        Section::Shortcuts => "keys keyboard",
        Section::About => "version licences update",
    }
}

fn present_preview(s: &mut AppState) {
    act(s, Action::PresentPreview);
}

fn show(s: &mut AppState, p: Product) {
    outputs::close(s);
    themes::to_product(s, p);
}

fn section(s: &mut AppState, sec: Section) {
    if s.themes.is_open() {
        s.ui.settings.last = sec;
        themes::leave(s, Then::Settings);
    } else {
        settings::open(s, sec);
    }
}

/// Every word typed begins a word of `name` or `also`. Smaller is better.
fn fits(typed: &str, name: &str, also: &str) -> Option<u8> {
    let (name, also) = (fold(name), fold(also));
    let begins = |text: &str, w: &str| text.split_whitespace().any(|t| t.starts_with(w));
    if !typed.split_whitespace().all(|w| begins(&name, w) || begins(&also, w)) {
        return None;
    }
    Some(if name.starts_with(typed) { 0 } else if typed.split_whitespace().all(|w| begins(&name, w)) { 1 } else { 2 })
}

/// "Open themes" and "go to outputs" name a page as well as "themes" does.
fn pages(s: &AppState, typed: &str) -> Vec<(u8, Found)> {
    let typed = ["go to ", "open ", "show "].iter().find_map(|w| typed.strip_prefix(w)).unwrap_or(typed);
    let mut all = found_in(&PAGES, Group::Pages, s, typed);
    all.sort_by_key(|(n, _)| *n);
    all
}

fn found_in(acts: &[Act], group: Group, s: &AppState, typed: &str) -> Vec<(u8, Found)> {
    acts.iter()
        .filter(|a| (a.when)(s))
        .filter_map(|a| {
            let name = (a.name)(s);
            let f = Found { group, glyph: a.glyph, title: name.into(), note: String::new(), hint: a.hint, go: Do::Act(a.go) };
            Some((fits(typed, name, a.also)?, f))
        })
        .collect()
}

fn actions(s: &AppState, typed: &str) -> Vec<(u8, Found)> {
    let mut all = found_in(&ACTS, Group::Actions, s, typed);
    if !typed.is_empty() {
        for code in s.bible().translations().into_iter().filter(|c| *c != s.core.primary) {
            let about = s.bible().about(&code).map(|a| a.title).unwrap_or_default();
            if let Some(n) = fits(typed, code.as_str(), &format!("{about} translation bible read")) {
                all.push((n, Found { group: Group::Actions, glyph: &icons::LANGUAGES, title: format!("Use {code}"), note: about, hint: "", go: Do::Translation(code) }));
            }
        }
        all.sort_by_key(|(n, _)| *n);
        all.truncate(ACTIONS);
    }
    all
}

fn verse(s: &AppState, p: Passage) -> Found {
    let words = s.bible().text(&s.core.primary, p.first()).map(|t| t.to_string()).unwrap_or_default();
    Found { group: Group::Verses, glyph: &icons::BOOK, title: s.label(p), note: words, hint: "Preview", go: Do::Verse(p) }
}

/// A reference, as far as it is typed.
fn reference(s: &AppState, typed: &str) -> Option<Found> {
    let r = bible::parse_reference(typed, &s.core.book_names)?;
    match r.passage().filter(|_| r.verse.is_some()) {
        Some(p) => s.bible().text(&s.core.primary, p.first()).is_some().then(|| verse(s, p)),
        None => {
            let book = bible::book_name(s.bible(), &s.core.primary, &s.core.book_names, r.book);
            Some(Found { group: Group::Verses, glyph: &icons::BOOK, title: format!("{book} {}", r.chapter), note: String::new(), hint: "Open", go: Do::Chapter(r.book, r.chapter) })
        }
    }
}

fn find_songs(s: &AppState, typed: &str) -> Vec<Found> {
    let q = Query { shelf: Shelf::All, limit: SONGS, ..Query::new(typed) };
    let named = |h: rhema_songs::search::Hit| {
        let number = h.hymn.as_ref().map(rhema_songs::model::HymnNumber::label);
        let who = h.by.map(|b| b.text).or(h.opening).unwrap_or_default();
        let note = h.line.map(|l| l.text).unwrap_or(who);
        let note = match number {
            Some(n) if note.is_empty() => n,
            Some(n) => format!("{n}, {note}"),
            None => note,
        };
        Found { group: Group::Songs, glyph: &icons::MUSIC, title: h.title.text, note, hint: "Open", go: Do::Song(h.song) }
    };
    s.songs.library.index.search(&q).hits.into_iter().map(named).collect()
}

fn look(s: &AppState, text: &str) -> Vec<Found> {
    let typed = fold(text);
    let (pages, acts) = (pages(s, &typed), actions(s, &typed));
    if typed.is_empty() {
        return if text.trim().is_empty() { pages.into_iter().chain(acts).map(|(_, f)| f).collect() } else { Vec::new() };
    }
    let mut verses: Vec<Found> = reference(s, text).into_iter().collect();
    // "John 3" is surely a reference; "so" may be a song, an action or Song of Solomon.
    let sure = !verses.is_empty() && typed.contains(|c: char| c.is_ascii_digit());
    if !sure && typed.chars().filter(|c| c.is_alphanumeric()).count() >= VERSE_LETTERS {
        verses.extend(s.bible().keyword_search(&s.core.primary, text.trim(), VERSES).into_iter().map(|p| verse(s, Passage::verse(p))));
    }
    let songs = find_songs(s, text);
    let mut sections: Vec<(u8, Found)> = Section::ALL
        .into_iter()
        .filter_map(|sec| {
            let n = fits(&typed, sec.label(), &format!("settings {}", also(sec)))?;
            Some((n, Found { group: Group::Settings, glyph: &icons::GEAR, title: sec.label().into(), note: String::new(), hint: "Open", go: Do::Section(sec) }))
        })
        .collect();
    sections.sort_by_key(|(n, _)| *n);
    let many = if "settings".starts_with(typed.as_str()) { Section::ALL.len() } else { SECTIONS };
    let sections = sections.into_iter().take(many).map(|(_, f)| f);

    // A page or an action by its name comes first, one found by another word after what it may be instead.
    let (named, other): (Vec<_>, Vec<_>) = acts.into_iter().partition(|(n, _)| *n < 2);
    let page_named = pages.iter().any(|(n, _)| *n < 2);
    let plain = |v: Vec<(u8, Found)>| v.into_iter().map(|(_, f)| f);
    let mut all = Vec::new();
    if sure {
        all.append(&mut verses);
    }
    let named_any = !named.is_empty();
    let mut pages = plain(pages).collect::<Vec<_>>();
    if page_named {
        all.append(&mut pages);
    }
    all.extend(plain(named));
    if named_any {
        all.extend(plain(other));
        all.extend(songs);
        all.extend(verses);
        all.append(&mut pages);
        all.extend(sections);
    } else {
        all.extend(songs);
        all.extend(verses);
        all.append(&mut pages);
        all.extend(plain(other));
        all.extend(sections);
    }
    all
}

/// Whether a question is waiting for its answer, which nothing may cover.
fn asked(s: &AppState) -> bool {
    s.setup.open || s.ui.confirm.is_some() || s.songs.ask.is_some() || s.outputs.ask.is_some() || s.themes.ask.is_some() || s.ui.settings.ask_network || s.ui.data.dialog().is_some()
}

pub fn open(s: &mut AppState, tx: &mut Tx) {
    if asked(s) {
        return;
    }
    s.ui.picker_open = false;
    s.ui.help_open = false;
    s.outputs.menu_open = false;
    s.songs.menu = None;
    begin(s, "");
    tx.focus(FIELD_KEY, true);
}

/// Opens it with `text` typed already.
pub fn begin(s: &mut AppState, text: &str) {
    s.ui.finder = Some(Box::new(Finder { edit: TextEdit::new(text), found: look(s, text), at: 0, searched: text.to_owned() }));
}

pub fn close(s: &mut AppState, tx: &mut Tx) {
    if s.ui.finder.take().is_some() {
        // Keys drive the desk again.
        tx.blur();
    }
}

/// Does what row `at` says.
pub fn choose(s: &mut AppState, at: usize, tx: &mut Tx) {
    refresh(s);
    let Some(go) = s.ui.finder.as_ref().and_then(|f| f.found.get(at)).map(|f| f.go.clone()) else { return };
    close(s, tx);
    match go {
        Do::Act(f) => f(s, tx),
        Do::Verse(p) => {
            show(s, Product::Bible);
            s.ui.results = None;
            act(s, Action::PreviewSet(p));
        }
        Do::Chapter(book, chapter) => {
            show(s, Product::Bible);
            s.ui.results = None;
            s.ui.browse = Some((book, chapter));
        }
        Do::Song(id) => {
            show(s, Product::Songs);
            songs::open(s, id);
        }
        Do::Translation(code) => act(s, Action::TranslationSet(code)),
        Do::Section(sec) => section(s, sec),
    }
}

/// Looks again when something else is typed.
fn refresh(s: &mut AppState) -> bool {
    let Some(text) = s.ui.finder.as_ref().filter(|f| f.edit.text != f.searched).map(|f| f.edit.text.clone()) else { return false };
    let found = look(s, &text);
    if let Some(f) = &mut s.ui.finder {
        (f.found, f.at, f.searched) = (found, 0, text);
    }
    true
}

pub(crate) fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    // Something that has to be answered came up meanwhile.
    if s.ui.finder.is_some() && asked(s) {
        close(s, tx);
        return true;
    }
    let changed = refresh(s);
    if changed {
        tx.scroll_center_unless_visible_in_instant(LIST_KEY, row_key(0));
    }
    changed
}

pub fn row_key(at: usize) -> String {
    format!("found-{at}")
}

/// Keys while it is open: none of them may reach the desk behind it. Returns whether the key was
/// used; the rest is typing.
pub(crate) fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let held = tx.key_repeat();
    match ev.key {
        Key::Escape | Key::Command('k') => {
            if !held {
                close(s, tx);
            }
        }
        Key::Enter => {
            if !held && let Some(at) = s.ui.finder.as_ref().map(|f| f.at) {
                choose(s, at, tx);
            }
        }
        Key::Down | Key::Up => {
            refresh(s);
            if let Some(f) = &mut s.ui.finder
                && !f.found.is_empty()
            {
                let n = f.found.len();
                f.at = if ev.key == Key::Down { (f.at + 1) % n } else { (f.at + n - 1) % n };
                tx.scroll_center_unless_visible_in_instant(LIST_KEY, row_key(f.at));
            }
        }
        Key::Tab => {}
        _ => return !tx.text_focused(),
    }
    true
}

/// What the button at the top says on hover.
pub const TIP: &str = concat!("Search everything (", cmd!("K"), ")");

