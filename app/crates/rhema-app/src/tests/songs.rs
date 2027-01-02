//! The Songs desk with a real library in a temporary folder. The words were written for these tests.

use rhema_core::{Action, LiveContent, OperatorVia, SongCue};
use rhema_songs::parse::GroupKind;
use rhema_ui::{AppState, dispatch};
use rhema_ui::songs::{self, Ask, Mode, SongEvent};
use rune::{Key, KeyEvent, Mods, QuitReason, QuitResponse, Runtime, TextEdit};

use super::home::{Home, until};
use super::{click, double_click, press, settle, text_key, v, wait};

const WORDS: &str = "[Verse 1]\nThe river sings a song of grace\nAnd every stone replies\n\n[Chorus]\nSing on, sing on, you hills of light\nThe King is passing by\n\n[Verse 2]\nThe valley wakes to hear Your voice\nAnd lifts its weary eyes\n\n[Chorus]";

fn desk(home: &Home) -> Runtime<AppState> {
    let mut rt = home.launch();
    until(&mut rt, "songs", |s| s.songs.loaded);
    click(&mut rt, "product-songs");
    rt
}

fn shown(s: &AppState) -> Option<&SongCue> {
    match &s.core.live.content {
        LiveContent::Song(c) => Some(c),
        _ => None,
    }
}

fn type_song(rt: &mut Runtime<AppState>, title: &str, words: &str) {
    click(rt, "paste-words");
    rt.update(|s, tx| {
        tx.blur();
        let Mode::Edit(e) = &mut s.songs.mode else { panic!("not editing") };
        e.title = TextEdit::new(title);
        e.words = TextEdit::new(words);
    });
    settle(rt);
}

pub(super) fn add_song(rt: &mut Runtime<AppState>, title: &str, words: &str) {
    type_song(rt, title, words);
    click(rt, "save-song");
    until(rt, "the song is saved", |s| matches!(s.songs.mode, Mode::Show) && s.songs.open.as_ref().is_some_and(|o| o.stored.song.title == title));
}

/// Two songs in a playlist, with the playlist open.
fn service(rt: &mut Runtime<AppState>) {
    for (n, title) in ["River Song", "Hills of Light"].into_iter().enumerate() {
        add_song(rt, title, WORDS);
        text_key(rt, "q");
        until(rt, "the song is in the playlist", |s| s.songs.rows.len() == n + 1);
    }
    let first = rt.state.songs.rows[0].entry;
    click(rt, &format!("entry-{first}"));
    assert_eq!(rt.state.songs.items.len(), 2);
}

#[test]
fn a_pasted_song_is_saved_and_shown_slide_by_slide() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    let parts: Vec<_> = rt.state.songs.items[0].chips.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(parts, ["Verse 1", "Chorus", "Verse 2", "Chorus", "Blank"]);
    assert_eq!(rt.state.songs.run[1].kind, Some(GroupKind::Chorus));
    assert!(shown(&rt.state).is_none(), "opening and saving never put anything on screen");

    press(&mut rt, Key::Enter, false);
    assert_eq!(shown(&rt.state).unwrap().number, 1);
    text_key(&mut rt, " ");
    assert_eq!(&*shown(&rt.state).unwrap().group, "Chorus");
    press(&mut rt, Key::Left, false);
    assert_eq!(shown(&rt.state).unwrap().number, 1);
    text_key(&mut rt, "3");
    assert_eq!(&*shown(&rt.state).unwrap().group, "Verse 2");
    press(&mut rt, Key::Down, false);
    assert_eq!(shown(&rt.state).unwrap().number, 3, "moving Preview leaves the screen alone");
    assert_eq!(rt.state.core.songs.preview_cue().unwrap().number, 4);

    // It is still there after a restart.
    drop(rt);
    let rt = desk(&home);
    assert_eq!(rt.state.songs.total(), 1);
}

#[test]
fn j_and_k_move_preview_and_command_s_saves_the_song() {
    let home = Home::new();
    let mut rt = desk(&home);
    type_song(&mut rt, "River Song", WORDS);
    rt.key(KeyEvent { key: Key::Command('s'), mods: Mods::CMD });
    until(&mut rt, "the song is saved", |s| matches!(s.songs.mode, Mode::Show) && s.songs.open.is_some());
    press(&mut rt, Key::Enter, false);
    let preview = |rt: &Runtime<AppState>| rt.state.core.songs.preview_cue().unwrap().number;
    let from = preview(&rt);
    text_key(&mut rt, "j");
    assert_eq!(preview(&rt), from + 1);
    text_key(&mut rt, "k");
    assert_eq!(preview(&rt), from);
    assert_eq!(shown(&rt.state).unwrap().number, 1, "the screen stays as it was");
}

#[test]
fn a_card_click_stages_and_a_double_click_shows() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    let card = |rt: &Runtime<AppState>, at: usize| songs::card_key(&rt.state.core.songs.run[at].key);
    let second = card(&rt, 1);
    click(&mut rt, &second);
    assert_eq!(rt.state.core.songs.preview_cue().unwrap().number, 2);
    assert!(shown(&rt.state).is_none());
    let third = card(&rt, 2);
    double_click(&mut rt, &third);
    assert_eq!(shown(&rt.state).unwrap().number, 3);
    click(&mut rt, "live-next");
    assert_eq!(shown(&rt.state).unwrap().number, 4);
}

#[test]
fn a_playlist_runs_from_song_to_song_and_can_be_changed_meanwhile() {
    let home = Home::new();
    let mut rt = desk(&home);
    service(&mut rt);
    press(&mut rt, Key::Enter, false);
    text_key(&mut rt, "]");
    assert_eq!(&*shown(&rt.state).unwrap().title, "Hills of Light");

    let first = rt.state.songs.rows[0].entry;
    let on_air = shown(&rt.state).cloned();
    rt.update(move |s, _| rhema_ui::EffectSink::songs(&mut *s.services.effects, songs::SongRequest::RemoveEntry(first)));
    until(&mut rt, "it is removed", |s| s.songs.rows.len() == 1);
    assert_eq!(shown(&rt.state).cloned(), on_air);
    click(&mut rt, "toast-undo");
    until(&mut rt, "it is back", |s| s.songs.rows.len() == 2);
    assert_eq!(rt.state.songs.rows[0].entry, first);
}

#[test]
fn editing_a_song_on_air_leaves_the_screen_alone() {
    let home = Home::new();
    let mut rt = desk(&home);
    service(&mut rt);
    press(&mut rt, Key::Enter, false);
    let before = shown(&rt.state).cloned();
    rt.update(|s, _| songs::edit_open(s));
    rt.update(|s, _| {
        let Mode::Edit(e) = &mut s.songs.mode else { panic!("not editing") };
        e.words = TextEdit::new(WORDS.replace("river", "ocean"));
    });
    settle(&mut rt);
    // Escape asks first; the second one would throw the changes away.
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.songs.editing().unwrap().asking);
    assert_eq!(shown(&rt.state).cloned(), before, "Escape in the editor is not Clear");
    click(&mut rt, "keep-editing");
    click(&mut rt, "save-song");
    until(&mut rt, "saved", |s| matches!(s.songs.mode, Mode::Show));
    assert_eq!(shown(&rt.state).cloned(), before);
    assert!(rt.state.songs.run[0].words.contains("ocean"));
    assert_eq!(rt.state.songs.items.len(), 2, "the playlist is still open");
}

#[test]
fn words_can_be_shown_without_saving_them() {
    let home = Home::new();
    let mut rt = desk(&home);
    type_song(&mut rt, "", WORDS);
    click(&mut rt, "show-unsaved");
    press(&mut rt, Key::Enter, false);
    assert_eq!(&*shown(&rt.state).unwrap().title, "The river sings a song of grace");
    assert_eq!(rt.state.songs.total(), 0);
}

#[test]
fn typing_in_the_editor_never_reaches_the_screen() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    click(&mut rt, "paste-words");
    text_key(&mut rt, " ");
    text_key(&mut rt, "3");
    press(&mut rt, Key::Enter, false);
    assert!(shown(&rt.state).is_none());
}

#[test]
fn a_song_file_is_imported_and_a_hymn_book_asks_its_name() {
    let home = Home::new();
    let mut rt = desk(&home);
    let song = home.path("River Song.txt");
    std::fs::write(&song, WORDS).unwrap();
    let book = home.path("abc.json");
    std::fs::write(&book, r#"{"hymns":[{"number":"1","title":"Morning Hill","lyrics":[{"type":"verse","index":1,"lines":["The hill is bright","The night is gone"]}]}]}"#).unwrap();
    rt.update(move |s, _| rhema_ui::EffectSink::songs(&mut *s.services.effects, songs::SongRequest::Import { paths: vec![song], book: None, same: None }));
    until(&mut rt, "the song opens", |s| s.songs.open.is_some());
    assert_eq!(rt.state.songs.total(), 1);
    rt.update(move |s, _| songs::receive(s, SongEvent::NeedsBook(vec![book])));
    settle(&mut rt);
    let Some(Ask::Book { code, .. }) = &rt.state.songs.ask else { panic!("no question") };
    assert_eq!(code.text, "ABC");
}

#[test]
fn switching_to_songs_moves_nothing_on_the_right_and_changes_nothing_on_screen() {
    let mut rt = super::desk(true);
    let place = |rt: &Runtime<AppState>| ["monitor-main", "monitor-preview", "show-on-screen", "live-next"].map(|k| rt.find(k).unwrap());
    let (before, live) = (place(&rt), rt.state.core.live.clone());
    click(&mut rt, "product-songs");
    assert_eq!(place(&rt), before);
    assert_eq!(rt.state.core.live, live);
    assert_eq!(rt.state.core.live_passage(), Some(v(1, 1, 9)));
    // With no song open, the song keys must not move the verse on screen.
    text_key(&mut rt, " ");
    assert_eq!(rt.state.core.live, live);
}

/// The desk with a pasted song that is not saved, on the Bible page.
fn unsaved(home: &Home) -> Runtime<AppState> {
    let mut rt = desk(home);
    type_song(&mut rt, "River Song", WORDS);
    click(&mut rt, "product-bible");
    rt
}

/// A test window notes the request; the real one ends the app.
fn asked_to_quit(rt: &Runtime<AppState>) -> bool {
    format!("{:?}", rt.shell_request) == "Some(Quit)"
}

#[test]
fn quitting_with_an_unsaved_song_asks_and_can_save_it_first() {
    let home = Home::new();
    let mut rt = unsaved(&home);
    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Defer);
    settle(&mut rt);
    assert!(!asked_to_quit(&rt));
    assert!(rt.find("leave-save").is_some(), "the question shows on every page");
    // The keys of the page underneath do nothing meanwhile.
    let live = rt.state.core.live.clone();
    text_key(&mut rt, " ");
    assert_eq!(rt.state.core.live, live);
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.songs.ask.is_none());
    assert!(rt.state.songs.editing().is_some(), "Cancel keeps the words");

    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Defer);
    settle(&mut rt);
    click(&mut rt, "leave-save");
    until(&mut rt, "it is saved", |s| s.songs.editing().is_none());
    settle(&mut rt);
    assert!(asked_to_quit(&rt), "Rhema closes by itself once the song is saved");
    drop(rt);
    assert_eq!(desk(&home).state.songs.total(), 1);
}

#[test]
fn quitting_can_throw_an_unsaved_song_away() {
    let home = Home::new();
    let mut rt = unsaved(&home);
    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Defer);
    settle(&mut rt);
    click(&mut rt, "leave-discard");
    settle(&mut rt);
    assert!(asked_to_quit(&rt));
    drop(rt);
    assert_eq!(desk(&home).state.songs.total(), 0);
}

#[test]
fn a_song_that_cannot_be_saved_keeps_rhema_open() {
    let home = Home::new();
    let mut rt = desk(&home);
    type_song(&mut rt, "", WORDS);
    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Defer);
    settle(&mut rt);
    click(&mut rt, "leave-save");
    assert!(rt.state.songs.editing().is_some());
    assert_eq!(rt.state.ui.toast.as_ref().unwrap().text, "Give the song a title");
    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Defer);
}

#[test]
fn a_quick_text_is_previewed_shown_and_put_in_the_playlist() {
    let home = Home::new();
    let mut rt = desk(&home);
    click(&mut rt, "quick-open");
    click(&mut rt, "quick-0");
    assert_eq!(rt.state.songs.quick.words.text, "Welcome");
    rt.update(|s, _| s.songs.quick.caption = TextEdit::new("Glad you came"));
    click(&mut rt, "quick-preview");
    assert!(shown(&rt.state).is_none(), "only Preview changed");
    press(&mut rt, Key::Enter, false);
    let cue = shown(&rt.state).unwrap();
    assert_eq!((&*cue.words, cue.caption.as_deref()), ("Welcome", Some("Glad you came")));
    let before = cue.clone();

    click(&mut rt, "quick-add-open");
    until(&mut rt, "it is in the playlist", |s| s.songs.rows.len() == 1);
    assert_eq!(shown(&rt.state), Some(&before));
    let row = format!("entry-{}", rt.state.songs.rows[0].entry);
    click(&mut rt, &row);
    assert!(rt.state.songs.text.is_none());
    assert_eq!(&*rt.state.core.songs.preview_cue().unwrap().words, "Welcome");
}

#[test]
fn a_quick_text_can_be_kept_for_next_time() {
    let home = Home::new();
    let mut rt = desk(&home);
    let before = rt.state.songs.library.templates.len();
    click(&mut rt, "quick-open");
    rt.update(|s, _| s.songs.quick.words = TextEdit::new("Harvest Sunday\nBring your friends"));
    click(&mut rt, "quick-keep");
    until(&mut rt, "it is kept", |s| s.songs.library.templates.len() == before + 1);
    drop(rt);
    let rt = desk(&home);
    assert_eq!(rt.state.songs.library.templates.last().unwrap().name, "Harvest Sunday");
}

/// `RHEMA_HYMNS=/path/book.json cargo test real_hymn_book -- --ignored`
#[test]
#[ignore = "needs a hymn book file"]
fn a_real_hymn_book_is_imported_and_found_by_number() {
    let home = Home::new();
    let mut rt = desk(&home);
    let file = std::path::PathBuf::from(std::env::var("RHEMA_HYMNS").unwrap());
    rt.update(move |s, _| rhema_ui::EffectSink::songs(&mut *s.services.effects, songs::SongRequest::Import { paths: vec![file], book: None, same: None }));
    until(&mut rt, "the question about the book", |s| s.songs.ask.is_some());
    click(&mut rt, "book-import");
    until(&mut rt, "the hymns", |s| s.songs.total() > 0);
    println!("{} hymns: {:?}", rt.state.songs.total(), rt.state.ui.toast.as_ref().map(|t| &t.text));
    rt.update(|s, _| s.songs.search = TextEdit::new("202"));
    settle(&mut rt);
    let hit = &rt.state.songs.page.hits[0];
    assert_eq!(hit.hymn.as_ref().unwrap().number, "202");
    let row = format!("song-{}", hit.song);
    click(&mut rt, &row);
    until(&mut rt, "the hymn opens", |s| s.songs.open.is_some());
    press(&mut rt, Key::Enter, false);
    assert_eq!(shown(&rt.state).unwrap().number, 1);
}

#[test]
#[ignore = "asks the real lyrics site"]
fn find_online_reaches_the_real_site() {
    let home = Home::new();
    let mut rt = desk(&home);
    click(&mut rt, "find-online-open");
    rt.update(|s, _| {
        let Mode::Find(f) = &mut s.songs.mode else { panic!("not finding") };
        f.search = TextEdit::new("amazing grace");
        songs::search_online(s);
    });
    until(&mut rt, "an answer", |s| matches!(&s.songs.mode, Mode::Find(f) if matches!(f.state, songs::FindState::Done(_) | songs::FindState::Failed(_))));
    let Mode::Find(f) = &rt.state.songs.mode else { panic!("not finding") };
    let songs::FindState::Done(hits) = &f.state else { panic!("the site could not be reached") };
    println!("{} songs found", hits.len());
    assert!(!hits.is_empty());
    click(&mut rt, "find-add");
    until(&mut rt, "it is in the library", |s| s.songs.total() == 1);
}

#[test]
fn a_song_found_online_keeps_its_singer_so_it_can_be_told_apart() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    click(&mut rt, "find-online-open");
    let words = "The river runs beside the road\nAnd never asks its way".to_owned();
    let found = rhema_songs::online::Found { id: 1, title: "River Song".into(), artist: "Harbour Choir".into(), album: None, site: Default::default(), words, parts: 1 };
    rt.update(|s, _| songs::receive(s, SongEvent::Found(Ok(vec![found]))));
    settle(&mut rt);
    click(&mut rt, "find-add");
    until(&mut rt, "it is saved", |s| s.songs.total() == 2);
    rt.update(|s, _| s.songs.search = TextEdit::new("river song"));
    settle(&mut rt);
    let mut by: Vec<_> = rt.state.songs.page.hits.iter().map(|h| h.by.as_ref().map(|b| b.text.clone())).collect();
    by.sort();
    assert_eq!(by, [None, Some("Harbour Choir".into())]);
    rt.update(|s, _| songs::edit_open(s));
    let editor = rt.state.songs.editing().unwrap();
    assert_eq!((editor.singer.text.as_str(), editor.author.text.as_str()), ("Harbour Choir", ""));
}

/// Two made-up hymnals where Rhema looks for them. `words` is hymn 1 of the first book.
fn put_hymnals(home: &Home, words: &str) {
    publish_hymnals(&home.data().join(crate::services::songs::HYMNALS_FOLDER), words);
}

pub(super) fn publish_hymnals(to: &std::path::Path, words: &str) {
    use rhema_songs::exchange::{Book, ReadOptions, SourceFile, Sources, read_files};
    let book = |code: &str, name: &str, hymns: &[(u32, &str)]| {
        let list: Vec<_> = hymns.iter().map(|(n, w)| serde_json::json!({"id": n, "title": format!("{name} {n}"), "verses": [[w]]})).collect();
        let files = vec![SourceFile { name: "book.json".into(), bytes: serde_json::to_vec(&list).unwrap() }];
        let options = ReadOptions { book: Some(Book { name: name.into(), code: code.into() }), ..ReadOptions::default() };
        read_files(&Sources { files, skipped: Vec::new() }, &options).unwrap()
    };
    let books = [
        book("HB", "Harbour Hymns", &[(1, words), (2, "Lanterns along the quay"), (10, "Home before the rain")]),
        book("VB", "Valley Hymns", &[(1, "Barley in the wind")]),
    ];
    rhema_songs::hymnals::publish(to, "2026-12-31", &books).unwrap();
}

#[test]
fn one_click_gets_every_hymnal_and_later_the_corrections() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    click(&mut rt, "song-shelf-1");
    click(&mut rt, "pull-hymnals");
    until(&mut rt, "it says there are none", |s| !s.songs.pulling);
    assert!(rt.state.ui.toast.as_ref().unwrap().text.contains("can't reach"));
    assert_eq!(rt.state.songs.total(), 1);

    put_hymnals(&home, "Boats upon the water");
    click(&mut rt, "pull-hymnals");
    until(&mut rt, "the hymnals", |s| !s.songs.pulling);
    let names: Vec<_> = rt.state.songs.library.books.iter().map(|b| (b.name.as_str(), b.songs)).collect();
    assert_eq!(names, [("Harbour Hymns", 3), ("Valley Hymns", 1)]);

    // A book opens in number order, and a hymn by its number.
    click(&mut rt, "book-HB");
    let numbers: Vec<_> = rt.state.songs.page.hits.iter().map(|h| h.hymn.as_ref().unwrap().number.clone()).collect();
    assert_eq!(numbers, ["1", "2", "10"]);
    click(&mut rt, "all-hymnals");
    assert!(songs::shows_books(&rt.state));
    rt.update(|s, _| s.songs.search = TextEdit::new("HB 10"));
    settle(&mut rt);
    assert_eq!(rt.state.songs.page.hits[0].title.text, "Harbour Hymns 10");

    // The church's songs are not among them, nor the other way round.
    assert_eq!(rt.state.songs.page.total, 1);
    click(&mut rt, "song-shelf-0");
    assert_eq!(rt.state.songs.page.total, 0);
    click(&mut rt, "look-in-hymnals");
    assert_eq!(rt.state.songs.page.total, 1);
    rt.update(|s, _| s.songs.search.clear());
    click(&mut rt, "song-shelf-0");
    let titles: Vec<_> = rt.state.songs.page.hits.iter().map(|h| h.title.text.as_str()).collect();
    assert_eq!(titles, ["River Song"]);

    put_hymnals(&home, "Boats upon the wide water");
    rt.update(|s, _| rhema_ui::settings::open(s, rhema_ui::settings::Section::Hymnals));
    settle(&mut rt);
    click(&mut rt, "hymnals-update");
    until(&mut rt, "the corrections", |s| !s.songs.pulling);
    assert_eq!(rt.state.songs.library.hymnals.as_ref().unwrap().version, 2);
    assert_eq!(rt.state.ui.toast.as_ref().unwrap().text, "1 hymn corrected");
    assert_eq!(rt.state.songs.total(), 5);
}

#[test]
fn a_hymn_book_can_be_imported_from_settings_on_any_page() {
    let home = Home::new();
    let mut rt = desk(&home);
    click(&mut rt, "product-bible");
    let file = home.path("GHX.json");
    std::fs::write(&file, r#"[{"id": 1, "title": "Lamp Song", "verses": [["Keep the lamp alight"]]}]"#).unwrap();
    rt.update(|s, _| rhema_ui::settings::open(s, rhema_ui::settings::Section::Hymnals));
    let import = |rt: &mut Runtime<AppState>, file: std::path::PathBuf| {
        rt.update(move |s, _| rhema_ui::EffectSink::songs(&mut *s.services.effects, songs::SongRequest::Import { paths: vec![file], book: None, same: None }));
        until(rt, "the question about the book", |s| s.songs.ask.is_some());
    };
    import(&mut rt, file.clone());
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.songs.ask.is_none() && rt.state.ui.settings.is_open(), "Escape answers the question and leaves Settings open");

    import(&mut rt, file);
    rt.update(|s, _| {
        let Some(Ask::Book { name, .. }) = &mut s.songs.ask else { panic!("no question") };
        *name = TextEdit::new("Lamp Book");
    });
    click(&mut rt, "book-import");
    until(&mut rt, "the book", |s| s.songs.library.books.len() == 1);
    assert_eq!(rt.state.songs.library.books[0].name, "Lamp Book");
}

/// `RHEMA_HYMNALS=/folder cargo test real_hymnals -- --ignored --nocapture`
#[test]
#[ignore = "needs the published hymnals"]
fn the_real_hymnals_come_in_with_one_click() {
    let home = Home::new();
    let mut rt = desk(&home);
    let to = home.data().join(crate::services::songs::HYMNALS_FOLDER);
    std::fs::create_dir_all(&to).unwrap();
    for f in std::fs::read_dir(std::env::var("RHEMA_HYMNALS").unwrap()).unwrap() {
        let f = f.unwrap();
        std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
    }
    click(&mut rt, "song-shelf-1");
    for _ in 0..2 {
        let start = std::time::Instant::now();
        rt.update(|s, _| songs::pull(s));
        until(&mut rt, "the hymnals", |s| !s.songs.pulling);
        println!("{:?}: {:?}", start.elapsed(), rt.state.ui.toast.as_ref().map(|t| &t.text));
    }
    for b in &rt.state.songs.library.books {
        println!("{} {} {}", b.code.as_deref().unwrap_or_default(), b.name, b.songs);
    }
    assert!(!rt.state.songs.library.books.is_empty());
}

#[test]
fn singers_are_narrowed_by_genre_and_letter() {
    let home = Home::new();
    let mut rt = desk(&home);
    click(&mut rt, "find-online-open");
    click(&mut rt, "find-by-1");
    let shown = |rt: &Runtime<AppState>| match &rt.state.songs.mode {
        Mode::Find(f) => f.singers.as_ref().unwrap().shown().map(|(_, a)| a).collect::<Vec<_>>(),
        _ => panic!("not finding"),
    };
    let every = shown(&rt).len();
    click(&mut rt, "genre-0");
    let afro = shown(&rt);
    assert!(!afro.is_empty() && afro.len() < every && afro.iter().all(|a| a.is_genre(0)));
    click(&mut rt, "letter-S");
    let with_s = shown(&rt);
    assert!(with_s.iter().any(|a| a.name == "Sinach") && with_s.iter().all(|a| a.is_genre(0) && a.letter() == 'S'));
    // The same letter again shows them all; so does "All".
    click(&mut rt, "letter-S");
    assert_eq!(shown(&rt).len(), afro.len());
    click(&mut rt, "genre-all");
    assert_eq!(shown(&rt).len(), every);
}

#[test]
fn a_song_is_picked_from_a_singers_list() {
    let home = Home::new();
    let mut rt = desk(&home);
    click(&mut rt, "find-online-open");
    click(&mut rt, "find-by-1");
    // Nobody is picked by a filter that leaves the singer out.
    rt.update(|s, _| {
        let Mode::Find(f) = &mut s.songs.mode else { panic!("not finding") };
        f.singers.as_mut().unwrap().filter = TextEdit::new("sinach");
    });
    settle(&mut rt);
    let (name, title) = {
        let Mode::Find(f) = &rt.state.songs.mode else { panic!("not finding") };
        let b = f.singers.as_ref().unwrap();
        (b.singer().unwrap().name.clone(), b.songs()[0].title.clone())
    };
    assert_eq!(name, "Sinach");
    // Picked without the network: the answer is given here.
    rt.update(|s, _| {
        let Mode::Find(f) = &mut s.songs.mode else { panic!("not finding") };
        let b = f.singers.as_mut().unwrap();
        b.wanted = Some(b.singer().unwrap().wanted(b.songs()[0]));
        songs::receive(s, SongEvent::Found(Ok(Vec::new())));
    });
    settle(&mut rt);
    click(&mut rt, "back-to-singer");
    assert!(rt.find("title-0").is_some(), "back on the singer's songs");

    rt.update(|s, _| {
        let Mode::Find(f) = &mut s.songs.mode else { panic!("not finding") };
        let b = f.singers.as_mut().unwrap();
        b.wanted = Some(b.singer().unwrap().wanted(b.songs()[0]));
        songs::receive(s, SongEvent::Found(Ok(Vec::new())));
    });
    settle(&mut rt);
    click(&mut rt, "find-paste");
    let e = rt.state.songs.editing().expect("a new song to paste words into");
    assert_eq!((e.title.text.as_str(), e.singer.text.as_str()), (title.as_str(), "Sinach"));
    assert_eq!(shown(&rt.state), None);
}

/// Words from the microphone, one more each time, then final.
fn sing(rt: &mut Runtime<AppState>, text: &str) {
    let words: Vec<&str> = text.split(' ').collect();
    let run = rhema_core::RunId(1);
    let feeds = &rt.state.core.feeds;
    let utterance = (feeds.transcript.finals.len() + feeds.sung.finals.len()) as u64 + 1;
    for n in 1..=words.len() + 1 {
        wait(rt, 0.4);
        let (detector, _keep) = flume::unbounded();
        let end_ms = rt.state.now.0;
        let segment = rhema_core::Segment { utterance, text: words[..n.min(words.len())].join(" ").into(), start_ms: end_ms.saturating_sub(400 * n as u64), end_ms, replayed: false };
        rt.update(|s, _| {
            let session = s.core.session;
            crate::services::listen::hear(s, run, session, segment, n > words.len(), &detector);
        });
    }
    settle(rt);
}

#[test]
fn the_song_on_screen_follows_the_singing() {
    use rhema_songs::following::State;
    use rhema_ui::songs::Follow;
    let home = Home::new();
    let mut rt = desk(&home);
    service(&mut rt);
    press(&mut rt, Key::Enter, false);
    let slide = |rt: &Runtime<AppState>| shown(&rt.state).map(|c| (c.item, c.number));
    let start = |rt: &mut Runtime<AppState>| {
        rt.update(|s, _| {
            s.listening.run = Some(rhema_core::RunId(1));
            s.core.on_air = true;
        });
    };
    start(&mut rt);
    sing(&mut rt, "the river sings a song of grace and every stone replies");
    assert_eq!((slide(&rt), songs::following(&rt.state)), (Some((0, 1)), Follow::Off), "off until it is asked for");

    text_key(&mut rt, "f");
    assert!(rt.state.core.songs.follow && !rt.state.core.follow, "the Bible's Follow is another one");
    assert_eq!(songs::following(&rt.state), Follow::On(State::Waiting));
    sing(&mut rt, "the river sings a song of grace and every stone replies");
    assert_eq!((slide(&rt), songs::following(&rt.state)), (Some((0, 2)), Follow::On(State::Following)));
    assert!(rt.find("song-following").is_some());

    // The operator goes back; the singers are taken to be there.
    press(&mut rt, Key::Left, false);
    sing(&mut rt, "sing on sing on you hills of light");
    assert_eq!(slide(&rt), Some((0, 1)));
    press(&mut rt, Key::Right, false);
    sing(&mut rt, "sing on sing on you hills of light the king is passing by");
    assert_eq!(slide(&rt), Some((0, 3)));

    // One click on a card is the operator's move too: the end of the old line does not undo it.
    let card = songs::card_key(&rt.state.core.songs.run[1].key);
    click(&mut rt, &card);
    sing(&mut rt, "the valley wakes to hear your voice");
    assert_eq!(slide(&rt), Some((0, 2)));
    let card = songs::card_key(&rt.state.core.songs.run[2].key);
    click(&mut rt, &card);
    assert_eq!(slide(&rt), Some((0, 3)));

    // Black: heard, but nothing moves. After it the words are found again.
    text_key(&mut rt, "b");
    assert_eq!(songs::following(&rt.state), Follow::Black);
    sing(&mut rt, "the valley wakes to hear your voice and lifts its weary eyes");
    assert_eq!(slide(&rt), Some((0, 3)));
    text_key(&mut rt, "b");
    sing(&mut rt, "sing on sing on you hills of light the king is passing by");
    assert_eq!(slide(&rt), Some((0, 4)), "the last words, and not on to Blank or the next song");

    // With LIVE off it can be practised: the song moves, and so does a click.
    rt.update(|s, _| s.core.on_air = false);
    let card = songs::card_key(&rt.state.core.songs.run[0].key);
    click(&mut rt, &card);
    assert_eq!(slide(&rt), Some((0, 1)));
    sing(&mut rt, "the river sings a song of grace and every stone replies");
    assert_eq!((slide(&rt), songs::following(&rt.state)), (Some((0, 2)), Follow::On(State::Following)));

    text_key(&mut rt, "c");
    sing(&mut rt, "the river sings a song of grace and every stone replies");
    assert_eq!((slide(&rt), songs::following(&rt.state)), (None, Follow::NoSong));
    click(&mut rt, "song-follow");
    assert_eq!(songs::following(&rt.state), Follow::Off);
}

#[test]
fn once_a_song_is_on_screen_a_click_moves_it_and_preview_stays_in_place() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    let card = |rt: &Runtime<AppState>, at: usize| songs::card_key(&rt.state.core.songs.run[at].key);
    assert!(rt.find("monitor-preview").is_some());
    let place = rt.find("monitor-preview");
    let first = card(&rt, 0);
    double_click(&mut rt, &first);
    let second = card(&rt, 1);
    click(&mut rt, &second);
    assert_eq!(shown(&rt.state).unwrap().number, 1, "off air, a click still goes to Preview");
    // Without a screen connected, LIVE asks first.
    rt.update(|s, _| s.core.on_air = true);
    settle(&mut rt);
    assert_eq!(rt.find("monitor-preview"), place);
    let third = card(&rt, 2);
    click(&mut rt, &third);
    assert_eq!(shown(&rt.state).unwrap().number, 3);
    click(&mut rt, "jump-0");
    assert_eq!(shown(&rt.state).unwrap().number, 1);
    rt.update(|s, _| songs::step_preview(s, true));
    settle(&mut rt);
    assert_eq!(shown(&rt.state).unwrap().number, 1, "the keys only stage");
    // A click never undoes Clear.
    rt.update(|s, _| {
        dispatch(s, Action::Clear, OperatorVia::Ui);
    });
    settle(&mut rt);
    click(&mut rt, &third);
    assert!(shown(&rt.state).is_none());
    assert_eq!(rt.find("monitor-preview"), place);
}

#[test]
fn the_words_being_sung_show_on_the_songs_page() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    assert!(rt.find("live-display").is_none());
    assert!(rt.find("listen-toggle").or(rt.find("listen-settings")).is_some(), "listening starts from here");
    let lines = |rt: &Runtime<AppState>| rt.state.core.feeds.sung.finals.iter().map(|l| l.text.to_string()).collect::<Vec<_>>();
    // What was preached stays on the Bible page.
    rt.update(|s, _| s.listening.run = Some(rhema_core::RunId(1)));
    click(&mut rt, "product-bible");
    sing(&mut rt, "open your bibles to the book of revelation");
    assert!(rt.find("transcript-scroll").is_some());
    click(&mut rt, "product-songs");
    assert!(rt.find("transcript-scroll").is_none() && lines(&rt).is_empty());
    sing(&mut rt, "the river sings a song of grace");
    assert!(rt.find("transcript-scroll").is_some());
    assert_eq!(lines(&rt), ["the river sings a song of grace"]);
    assert_eq!(rt.state.core.feeds.transcript.finals.len(), 1, "and the singing stays off the Bible page");
    rt.update(|s, _| {
        rhema_ui::apply(s, rhema_core::Input::RunEnded(rhema_core::RunId(1)));
        dispatch(s, Action::SessionNew, OperatorVia::Ui);
    });
    settle(&mut rt);
    assert!(lines(&rt).is_empty(), "a new session starts afresh");
}

#[test]
fn a_song_is_deleted_from_the_list_after_asking() {
    let home = Home::new();
    let mut rt = desk(&home);
    add_song(&mut rt, "River Song", WORDS);
    let id = rt.state.songs.open.as_ref().unwrap().stored.song.id;
    rt.update(|s, _| s.ui.hovered = Some(format!("song-{id}")));
    settle(&mut rt);
    click(&mut rt, &format!("delete-{id}"));
    assert!(rt.find("song-ask").is_some());
    click(&mut rt, "song-delete-ok");
    service(&mut rt);
    assert!(rt.find(&format!("song-{id}")).is_none());
    assert!(rt.state.songs.open.is_none());
}
