//! The Songs desk with a made-up service on it. Every word here was written for this demo.

use std::collections::HashMap;
use std::sync::Arc;

use rhema_core::{Action, Input, OperatorVia, RunId, Segment};
use rhema_songs::model::{EntryId, EntryItem, HymnNumber, LibraryId, Playlist, PlaylistEntry, PlaylistId, PlaylistInfo, QuickText, Song};
use rhema_songs::online::Found;
use rhema_songs::parse::{ParseOptions, parse};
use rhema_songs::search::{SearchIndex, Shelf};
use rhema_songs::store::StoredSong;
use rhema_ui::songs::{self, Find, FindState, Library, Mode, SongEvent};
use rhema_ui::{AppState, Product, dispatch};
use rune::TextEdit;

const MERCY: &str = "[Verse 1]\nBefore the light had touched the hill,\nYour mercy found me sleeping\nYou called my name, the night stood still,\nand held me in Your keeping\n\n\
[Chorus]\nSo let the morning hear us sing,\nthe stone is rolled, the doors are wide\nAll glory to the risen King,\nwho walks the valley by our side\n\n\
[Verse 2]\nWhen every road was closed to me,\nYou made a path through water\nYou spoke, and all the chains fell free\nfrom every son and daughter\n\n[Chorus]\n\n\
[Verse 3]\nAnd when the final dawn shall break\nand every sorrow ceases\nWe'll stand together for Your sake\nwith joy that still increases\n\n\
[Tag]\nAll glory, all glory,\nall glory to the King";
const FAITHFUL: &str = "[Verse 1]\nThrough every year Your hand has led,\nthrough plenty and through need\nYou gave Your people daily bread\nand planted us like seed\n\n\
[Chorus]\nFaithful then and faithful now,\nYour word has never failed\nEvery knee will gladly bow\nbefore the love that prevailed\n\n\
[Verse 2]\nOur fathers sang it in the field,\nour mothers in the rain\nThe promise that Your mouth has sealed\nwill never fall in vain\n\n[Chorus]";

fn song(title: &str, words: &str, author: &str, hymn: Option<&str>) -> Song {
    let mut s = Song::new(title, &parse(words, &ParseOptions::default()));
    s.credits.authors = vec![author.into()];
    s.credits.hymn = hymn.map(|n| HymnNumber { book: Some("SBK".into()), number: n.into() });
    s
}

/// The desk in the middle of a song.
pub fn show(s: &mut AppState) {
    crate::demo::seed(s);
    s.ui.product = Product::Songs;
    let set = [
        song("Mercy at the Dawn", MERCY, "Sample words", None),
        song("Faithful Then and Now", FAITHFUL, "Sample words", None),
        song("New Every Morning", "New every morning, new every day,\nYour kindness goes before me", "Sample words", None),
        song("Joy in the Morning", "[Verse 1]\nJoy in the morning, peace in the night,\nwe rest in the love of the Father", "Sample words", Some("88")),
    ];
    let mut same = song("New Every Morning", "The night is gone, the morning sings,\nwe wake beneath Your wings", "Ada Obi", None);
    same.credits.authors.push("Femi Cole".into());
    same.credits.singer = Some("Harbour Choir".into());
    let mut unknown = song("New Every Morning", "Every morning brings a song", "", None);
    unknown.credits.authors.clear();
    let mut index = SearchIndex::default();
    index.put(&same);
    index.put(&unknown);
    set.iter().for_each(|x| index.put(x));
    let mut entries: Vec<PlaylistEntry> = set
        .iter()
        .map(|x| PlaylistEntry { id: EntryId::new(), item: EntryItem::Song { song: x.id, arrangement: x.default_arrangement(), arrangement_changed: false }, theme: None })
        .collect();
    entries.insert(2, PlaylistEntry { id: EntryId::new(), item: EntryItem::Text(QuickText { words: "Welcome".into(), caption: None }), theme: None });
    let info = PlaylistInfo { id: PlaylistId::new(), library: None, name: "Sunday 9am".into() };
    let stored = |x: Song| (x.id, Arc::new(StoredSong { song: x, revision: 1, saved_at: 0 }));
    let library = Library {
        index: Arc::new(index),
        playlists: vec![info.clone()],
        playlist: Some(Playlist { info, entries }),
        templates: rhema_songs::model::built_in_templates(),
        books: Vec::new(),
        hymnals: None,
        songs: set.into_iter().map(stored).collect::<HashMap<_, _>>(),
    };
    songs::receive(s, SongEvent::Library(library));
    songs::show_desk(s);
    songs::present(s, 3);
    dispatch(s, Action::LiveSet(true), OperatorVia::Ui);
    s.songs.search = TextEdit::new("morning");
    s.ui.toast = None;
    // The pointer is on a song, so that its buttons are in the picture.
    s.ui.hovered = s.songs.library.songs.values().find(|x| x.song.title == "Mercy at the Dawn").map(|x| format!("song-{}", x.song.id));
}

/// Words as they come while people sing.
fn sing(s: &mut AppState, text: &str) {
    let run = s.core.run.unwrap_or(RunId(1));
    let utterance = s.core.feeds.transcript.finals.iter().chain(&s.core.feeds.sung.finals).map(|f| f.utterance).max().unwrap_or(0) + 1;
    s.now = s.now.plus(6_000);
    let segment = Segment { utterance, text: text.into(), start_ms: s.now.0 - 6_000, end_ms: s.now.0, replayed: false };
    let session = s.core.session;
    rhema_ui::apply(s, Input::Transcript { segment: segment.clone(), is_final: true, session, run });
    songs::heard(s, &segment, true);
}

/// Follow is on, and has gone on from the chorus to the second verse.
pub fn following(s: &mut AppState) {
    show(s);
    rhema_ui::apply(s, Input::RunStarted(RunId(1)));
    dispatch(s, Action::SongFollowSet(true), OperatorVia::Ui);
    songs::present(s, 1);
    sing(s, "so let the morning hear us sing");
    sing(s, "the stone is rolled the doors are wide");
    sing(s, "all glory to the risen king");
    sing(s, "who walks the valley by our side");
    sing(s, "when every road was closed to me");
}

/// Somebody has been talking for a while.
pub fn following_lost(s: &mut AppState) {
    following(s);
    sing(s, "thank you so much for being here with us today it means a lot");
    sing(s, "please find somebody near you shake a hand and tell them welcome");
}

pub fn hymnal_settings(s: &mut AppState) {
    hymnals(s);
    rhema_ui::settings::open(s, rhema_ui::settings::Section::Hymnals);
}

/// Made-up hymnals, so that no real book's words are in the app.
pub fn hymnals(s: &mut AppState) {
    show(s);
    let book = |name: &str, code: &str, songs| rhema_songs::model::Library { id: LibraryId::new(), name: name.into(), code: Some(code.into()), songs };
    s.songs.library.books = vec![book("Harbour Hymns", "HH", 465), book("Sample Book of Praise", "SBK", 260), book("Songs of the Valley Church", "SVC", 620)];
    let index = Arc::make_mut(&mut s.songs.library.index);
    // One of the hymns is already there; the counts in the picture add up.
    (1..465 + 260 + 620).for_each(|n: u32| index.put(&song(&format!("Hymn {n}"), "Sample words", "", Some(&n.to_string()))));
    s.songs.library.hymnals = Some(rhema_songs::hymnals::Have { version: 3, date: "2026-12-31".into() });
    s.songs.search.clear();
    songs::show_shelf(s, Shelf::Hymnals);
}

pub fn edit(s: &mut AppState) {
    show(s);
    songs::edit_open(s);
}

pub fn quick(s: &mut AppState) {
    show(s);
    s.songs.quick.words = TextEdit::new("Welcome\nWe are glad you are here");
    s.songs.quick.caption = TextEdit::new("Service starts at 9am");
    s.songs.mode = Mode::Text;
}

pub fn import(s: &mut AppState) {
    show(s);
    songs::open_import(s);
}

pub fn leaving(s: &mut AppState) {
    edit(s);
    s.songs.ask = Some(songs::Ask::Leaving(rhema_ui::themes::Then::Quit));
}

pub fn find(s: &mut AppState) {
    show(s);
    let mut f = Find::default();
    f.search = TextEdit::new("mercy at the dawn");
    f.state = FindState::Searching;
    s.songs.mode = Mode::Find(Box::new(f));
    let found = |id, title: &str, artist: &str, words: &str, parts| Found { id, title: title.into(), artist: artist.into(), album: None, site: Default::default(), words: words.replace("[Chorus]\n\n", ""), parts };
    let plain: String = MERCY.lines().filter(|l| !l.starts_with('[')).collect::<Vec<_>>().join("\n");
    let all = vec![
        found(1, "Mercy at the Dawn", "Grace City Choir", &plain, 6),
        found(2, "Mercy at Dawn", "The Harbour Singers", FAITHFUL, 4),
        found(3, "Dawn of Mercy", "Northgate Youth", FAITHFUL, 3),
    ];
    songs::receive(s, SongEvent::Found(Ok(all)));
}

pub fn singers(s: &mut AppState) {
    show(s);
    s.songs.mode = Mode::Find(Box::default());
    songs::find_by(s, 1);
    let at = rhema_songs::singers::all().iter().position(|a| a.name == "Hillsong").unwrap_or(0);
    songs::pick_genre(s, Some(5));
    songs::pick_letter(s, 'H');
    songs::pick_singer(s, at);
}

/// A song picked from a singer's list that nobody has the words of.
pub fn no_words(s: &mut AppState) {
    singers(s);
    let first = rhema_songs::singers::all().iter().find(|a| a.name == "Hillsong").and_then(|a| a.songs.first());
    if let Some(first) = first {
        songs::pick_title(s, first);
        songs::receive(s, SongEvent::Found(Ok(Vec::new())));
    }
}
