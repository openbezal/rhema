//! All words here were written for these tests.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::*;
use crate::exchange::{
    Asset, Book, Incoming, Note, ReadOptions, SkipReason, SourceFile, Sources, read_files,
};
use crate::model::{
    ArrangementId, AtZero, EntryItem, HymnNumber, PlaylistId, QuickText, Song, Timer, TimerId,
    TimerKind, TimerState,
};
use crate::parse::{ParseOptions, parse};
use crate::run::Place;

fn song(title: &str, words: &str) -> Song {
    Song::new(title, &parse(words, &ParseOptions::default()))
}

fn setup() -> (TempDir, SongStore) {
    let d = tempfile::tempdir().unwrap();
    let o = SongStore::open(&d.path().join(SONGS_FILE)).unwrap();
    assert!(o.created && o.damaged.is_empty());
    (d, o.store)
}

fn file(d: &TempDir) -> PathBuf {
    d.path().join(SONGS_FILE)
}

fn reopen(d: &TempDir, s: SongStore) -> SongStore {
    s.close().unwrap();
    let o = SongStore::open(&file(d)).unwrap();
    assert!(!o.created && o.damaged.is_empty());
    o.store
}

fn text(words: &str) -> QuickText {
    QuickText {
        words: words.into(),
        caption: None,
    }
}

// --- songs ---

#[test]
fn songs_survive_a_reopen_and_stale_saves_are_refused() {
    let (d, mut s) = setup();
    let mut a = song("Kite", "[Verse 1]\nString in hand\n[Chorus]\nUp, up");
    a.credits.authors = vec!["Ada Obi".into()];
    assert_eq!(s.save_song(&a, 0).unwrap().revision, 1);
    let mut s = reopen(&d, s);
    assert_eq!(s.song(a.id).unwrap().song, a);
    assert_eq!(s.songs_with_title("KITE!"), [a.id]);
    assert_eq!(s.search(&Query::new("string hand")).total, 1);

    a.title = "Red Kite".into();
    s.save_song(&a, 1).unwrap();
    let stale = s.save_song(&a, 1);
    assert!(matches!(
        stale,
        Err(StoreError::Stale {
            expected: 1,
            actual: 2
        })
    ));
    let mut bad = a.clone();
    bad.title = " ".into();
    assert!(matches!(s.save_song(&bad, 2), Err(StoreError::Song(_))));
    assert_eq!(s.song(a.id).unwrap().revision, 2);
    assert!(s.songs_with_title("kite").is_empty());
    assert_eq!(s.songs_with_title("red kite"), [a.id]);
}

#[test]
fn twenty_revisions_are_kept_and_can_be_restored() {
    let (_d, mut s) = setup();
    let mut a = song("Take 1", "Words");
    for i in 0..25_u64 {
        a.title = format!("Take {}", i + 1);
        s.save_song(&a, i).unwrap();
    }
    let h: Vec<_> = s
        .history(a.id)
        .unwrap()
        .iter()
        .map(|r| r.revision)
        .collect();
    assert_eq!(h, (6..=25).rev().collect::<Vec<_>>());
    assert!(matches!(s.song_at(a.id, 5), Err(StoreError::NotFound(_))));
    assert_eq!(s.restore_revision(a.id, 6).unwrap().revision, 26);
    assert_eq!(s.song(a.id).unwrap().song.title, "Take 6");
}

#[test]
fn deleting_says_where_a_song_is_used_and_is_refused_on_air() {
    let (_d, mut s) = setup();
    let (a, b) = (song("A", "La"), song("B", "Li"));
    for x in [&a, &b] {
        s.save_song(x, 0).unwrap();
    }
    let p = s.create_playlist("Sunday", None).unwrap();
    for x in [&a, &b, &a] {
        s.add_song_entry(p, x.id, None, None).unwrap();
    }
    assert_eq!(s.used_in(a.id).unwrap()[0].name, "Sunday");
    assert!(matches!(
        s.delete_song(a.id, Some(a.id)),
        Err(StoreError::OnAir)
    ));
    let gone = s.delete_song(a.id, Some(b.id)).unwrap();
    assert_eq!((gone.title.as_str(), gone.removed_from.len()), ("A", 1));
    assert_eq!(s.playlist(p).unwrap().entries.len(), 1);
    assert!(s.history(a.id).unwrap().is_empty());
    assert!(s.songs_with_title("a").is_empty());
    assert!(matches!(
        s.delete_song(a.id, None),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn an_entry_is_flagged_when_its_arrangement_loses_a_part() {
    let (_d, mut s) = setup();
    let mut a = song("A", "[Verse 1]\nLa\n[Bridge]\nLo\n[Chorus]\nLi");
    let short = a.add_arrangement("Short").unwrap();
    let bridge = a.groups()[1].id;
    a.set_order(short, &[bridge]).unwrap();
    s.save_song(&a, 0).unwrap();
    let p = s.create_playlist("P", None).unwrap();
    let e1 = s.add_song_entry(p, a.id, None, None).unwrap();
    let e2 = s.add_song_entry(p, a.id, Some(short), None).unwrap();
    let flags = |s: &SongStore| -> Vec<bool> {
        let list = s.playlist(p).unwrap().entries;
        list.iter()
            .map(|e| {
                matches!(
                    e.item,
                    EntryItem::Song {
                        arrangement_changed: true,
                        ..
                    }
                )
            })
            .collect()
    };
    a.set_lyrics("[Verse 1]\nLa la\n[Bridge]\nLo\n[Chorus]\nLi", 2);
    s.save_song(&a, 1).unwrap();
    assert_eq!(flags(&s), [false, false]);
    a.set_lyrics("[Verse 1]\nLa la\n[Chorus]\nLi", 2);
    s.save_song(&a, 2).unwrap();
    assert_eq!(flags(&s), [false, true], "the automatic one just follows");
    s.acknowledge_entry(p, e2).unwrap();
    assert_eq!(flags(&s), [false, false]);
    a.delete_arrangement(short).unwrap();
    s.save_song(&a, 3).unwrap();
    assert_eq!(flags(&s), [false, true]);
    s.set_entry_arrangement(p, e2, a.default_arrangement())
        .unwrap();
    assert_eq!(flags(&s), [false, false]);
    assert!(s.set_entry_arrangement(p, e1, short).is_err());
}

#[test]
fn splitting_all_songs_again() {
    let (_d, mut s) = setup();
    let a = song("A", "One\ntwo\nthree\nfour");
    let mut b = song("B", "One\ntwo\nthree\nfour");
    b.lines_per_slide = Some(2);
    s.save_song(&a, 0).unwrap();
    s.save_song(&b, 0).unwrap();
    assert_eq!(s.resplit_all(4).unwrap(), 1);
    assert_eq!(s.song(a.id).unwrap().song.slide_count(), 1);
    assert_eq!(s.song(b.id).unwrap().song.slide_count(), 2);
    assert_eq!(s.resplit_all(4).unwrap(), 0);
}

// --- playlists, libraries, texts, timers ---

#[test]
fn playlist_editing() {
    let (d, mut s) = setup();
    let a = song("A", "La");
    s.save_song(&a, 0).unwrap();
    let p = s.create_playlist("Sunday", None).unwrap();
    let e1 = s.add_song_entry(p, a.id, None, None).unwrap();
    let e2 = s.add_text_entry(p, text("Welcome"), Some(0)).unwrap();
    let e3 = s.add_text_entry(p, text("Bye"), None).unwrap();
    let ids = |s: &SongStore, p: PlaylistId| -> Vec<_> {
        s.playlist(p)
            .unwrap()
            .entries
            .iter()
            .map(|e| e.id)
            .collect()
    };
    assert_eq!(ids(&s, p), [e2, e1, e3]);
    s.move_entry(p, e2, 99).unwrap();
    assert_eq!(ids(&s, p), [e1, e3, e2]);
    let gone = s.remove_entry(p, e3).unwrap();
    assert_eq!(ids(&s, p), [e1, e2]);
    s.restore_entry(gone.clone()).unwrap();
    s.restore_entry(gone).unwrap();
    assert_eq!(ids(&s, p), [e1, e3, e2]);
    s.set_entry_theme(p, e1, Some("night".into())).unwrap();
    assert!(matches!(
        s.add_text_entry(p, text("  "), None),
        Err(StoreError::NoWords)
    ));

    let copy = s.duplicate_playlist(p, "Copy").unwrap();
    let copied = s.playlist(copy).unwrap().entries;
    assert_eq!(copied.len(), 3);
    assert_ne!(copied[0].id, e1);
    assert_eq!(copied[0].theme.as_deref(), Some("night"));

    let s = reopen(&d, s);
    let run = s.run_playlist(p).unwrap();
    let blanks: Vec<_> = run.iter().map(|r| r.key.place == Place::Blank).collect();
    assert_eq!(blanks, [false, true, false, false]);
}

#[test]
fn libraries_and_books() {
    let (_d, mut s) = setup();
    let mut a = song("A", "La");
    a.credits.hymn = Some(HymnNumber {
        book: Some("TH".into()),
        number: "7".into(),
    });
    s.save_song(&a, 0).unwrap();
    let mut b = song("B", "Li");
    b.credits.hymn = Some(HymnNumber {
        book: Some("th".into()),
        number: "7".into(),
    });
    assert!(matches!(
        s.save_song(&b, 0),
        Err(StoreError::NumberTaken(_))
    ));
    b.credits.hymn = Some(HymnNumber {
        book: Some("XX".into()),
        number: "7".into(),
    });
    s.save_song(&b, 0).unwrap();

    let l = s.create_library("Test Hymns", Some("TH")).unwrap();
    assert!(matches!(
        s.create_library("test hymns", None),
        Err(StoreError::NameTaken)
    ));
    assert!(matches!(
        s.create_library("Other", Some("t h")),
        Err(StoreError::CodeTaken(_))
    ));
    assert!(matches!(
        s.create_library("Other", Some("7")),
        Err(StoreError::BadCode)
    ));
    s.add_to_library(l, a.id).unwrap();
    let mut q = Query::new("7");
    assert_eq!(s.search(&q).total, 2);
    q.library = Some(l);
    let hit = s.search(&q).hits.remove(0);
    assert_eq!((hit.song, hit.book.as_deref()), (a.id, Some("Test Hymns")));
    let p = s.create_playlist("P", Some(l)).unwrap();
    s.remove_from_library(l, a.id).unwrap();
    assert_eq!(s.libraries().unwrap()[0].songs, 0);
    s.rename_library(l, "Hymns").unwrap();
    s.delete_library(l).unwrap();
    assert_eq!(s.playlist(p).unwrap().info.library, None);
    s.song(a.id).unwrap();
}

#[test]
fn templates_and_timers() {
    let (d, mut s) = setup();
    let built_in = s.templates().unwrap().len();
    let t = s.add_template("Tea", &text("Tea is served")).unwrap();
    let mut timer = Timer {
        id: TimerId::new(),
        name: "Start".into(),
        kind: TimerKind::Countdown { length_ms: 300_000 },
        at_zero: AtZero::Message("Now".into()),
        state: TimerState::Ready,
    };
    s.save_timer(&timer).unwrap();
    timer.state = TimerState::Running { started_at_ms: 5 };
    s.save_timer(&timer).unwrap();
    let mut s = reopen(&d, s);
    assert_eq!(s.timers().unwrap(), [timer.clone()]);
    assert_eq!(s.templates().unwrap()[built_in].name, "Tea");
    s.delete_template(t).unwrap();
    s.delete_timer(timer.id).unwrap();
    assert!(s.delete_timer(timer.id).is_err());
    assert_eq!(s.templates().unwrap().len(), built_in);
}

// --- damage ---

#[test]
fn bad_files_are_reported_and_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let path = file(&d);
    let unreadable = |p: &Path| matches!(SongStore::open(p), Err(StoreError::Unreadable { .. }));
    for bytes in [&b""[..], b"not a library at all", &[0; 5000]] {
        fs::write(&path, bytes).unwrap();
        assert!(unreadable(&path));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::remove_file(&path).unwrap();
    assert!(unreadable(d.path()), "a folder");
    let c = Connection::open(&path).unwrap();
    c.execute_batch("CREATE TABLE x (a); PRAGMA user_version = 99;")
        .unwrap();
    drop(c);
    assert!(unreadable(&path), "from a newer version");
}

#[test]
fn a_damaged_library_never_panics() {
    let (d, mut s) = setup();
    for i in 0..60 {
        s.save_song(
            &song(&format!("Song {i}"), &format!("Words {i}\n").repeat(9)),
            0,
        )
        .unwrap();
    }
    s.close().unwrap();
    let good = fs::read(file(&d)).unwrap();
    let bad = d.path().join("bad.sqlite3");
    let (mut refused, mut n) = (0, 3_usize);
    for _ in 0..150 {
        let mut b = good.clone();
        for _ in 0..40 {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
            let at = n % b.len();
            b[at] ^= 0xa5;
        }
        fs::write(&bad, &b).unwrap();
        match SongStore::open(&bad) {
            Err(StoreError::Unreadable { .. }) => refused += 1,
            Err(e) => panic!("{e}"),
            Ok(o) => {
                let _ = o.store.search(&Query::new("words"));
            }
        }
        for side in ["-wal", "-shm"] {
            let _ = fs::remove_file(d.path().join(format!("bad.sqlite3{side}")));
        }
    }
    assert!(refused > 50, "{refused}");
}

#[test]
fn one_damaged_song_does_not_lose_the_others() {
    let (d, mut s) = setup();
    let (a, b) = (song("A", "La"), song("B", "Li"));
    s.save_song(&a, 0).unwrap();
    s.save_song(&b, 0).unwrap();
    s.conn
        .execute(
            "UPDATE songs SET doc = '{\"half' WHERE id = ?1",
            [a.id.to_string()],
        )
        .unwrap();
    s.close().unwrap();
    let mut o = SongStore::open(&file(&d)).unwrap();
    assert_eq!((o.damaged.len(), o.damaged[0].title.as_str()), (1, "A"));
    assert_eq!(o.store.search(&Query::new("")).total, 1);
    assert!(o.store.song(a.id).is_err());
    assert!(o.store.save_song(&a, 1).is_err(), "never overwritten");
    // The last good words are still in the history.
    assert_eq!(o.store.song_at(a.id, 1).unwrap(), a);
}

/// Copies the files as a power cut would leave them, at every stage of saving.
#[test]
fn a_crash_while_saving_keeps_the_last_save() {
    let (d, mut s) = setup();
    let mut a = song("Before", "La");
    s.save_song(&a, 0).unwrap();
    let crash = tempfile::tempdir().unwrap();
    let copy = |wal_len: Option<usize>| {
        let to = crash.path().join(SONGS_FILE);
        let wal = |p: &Path| PathBuf::from(format!("{}-wal", p.display()));
        let _ = fs::remove_file(format!("{}-shm", to.display()));
        fs::copy(file(&d), &to).unwrap();
        let mut w = fs::read(wal(&file(&d))).unwrap();
        w.truncate(wal_len.unwrap_or(w.len()));
        fs::write(wal(&to), w).unwrap();
        SongStore::open(&to).unwrap()
    };
    let title = |o: Opened| {
        assert!(o.damaged.is_empty());
        let t = o.store.song(a.id).unwrap().song.title;
        o.store.close().unwrap();
        t
    };
    let before = fs::metadata(format!("{}-wal", file(&d).display()))
        .unwrap()
        .len() as usize;

    // Written, not committed.
    let mut b = a.clone();
    b.title = "After".into();
    b.lyrics = b.lyrics.clone();
    {
        let tx = s.conn.unchecked_transaction().unwrap();
        songs::put(&tx, &b, 1).unwrap();
        assert_eq!(title(copy(None)), "Before");
    }
    // Committed, but the disk kept only part of it.
    s.save_song(&b, 1).unwrap();
    let after = fs::metadata(format!("{}-wal", file(&d).display()))
        .unwrap()
        .len() as usize;
    assert!(after > before);
    let step = (after - before) / 40 + 1;
    for len in (before..after).step_by(step) {
        assert_eq!(title(copy(Some(len))), "Before", "cut at {len}");
    }
    assert_eq!(title(copy(None)), "After");
    a.title = "After".into();
    assert_eq!(s.song(a.id).unwrap().song, a);
}

// --- backups ---

const DAY: Duration = Duration::from_secs(86_400);

#[test]
fn daily_backups() {
    let (d, mut s) = setup();
    let dir = d.path().join("backups");
    let now = UNIX_EPOCH + DAY * 20_000;
    s.save_song(&song("A", "La"), 0).unwrap();
    let BackupOutcome::Written(first) = s.backup_daily(&dir, now, 0).unwrap() else {
        panic!()
    };
    assert!(matches!(
        s.backup_daily(&dir, now, 0).unwrap(),
        BackupOutcome::AlreadyDone(_)
    ));
    fs::write(dir.join("songs-mine.sqlite3"), "keep me").unwrap();
    for i in 1..=15 {
        s.backup_daily(&dir, now + DAY * i, 3600).unwrap();
    }
    let list = list_backups(&dir).unwrap();
    assert_eq!(list.len(), KEEP_BACKUPS);
    assert!(list.windows(2).all(|w| w[0].day > w[1].day));
    assert!(!first.exists());
    assert!(dir.join("songs-mine.sqlite3").exists());
    // Midnight is the operator's.
    let late = UNIX_EPOCH + DAY * 30_001 - Duration::from_secs(1800);
    let BackupOutcome::Written(a) = s.backup_daily(&dir, late, 0).unwrap() else {
        panic!()
    };
    let BackupOutcome::Written(b) = s.backup_daily(&dir, late, 3600).unwrap() else {
        panic!()
    };
    assert_ne!(a, b);

    let blocked = d.path().join("file");
    fs::write(&blocked, "x").unwrap();
    assert!(s.backup_daily(&blocked, now, 0).is_err());
}

#[test]
fn restoring_a_backup() {
    let (d, mut s) = setup();
    let dir = d.path().join("backups");
    let a = song("Kept", "La");
    s.save_song(&a, 0).unwrap();
    s.backup_daily(&dir, UNIX_EPOCH + DAY, 0).unwrap();
    s.close().unwrap();
    let copy = list_backups(&dir).unwrap().remove(0).path;
    fs::write(file(&d), "broken").unwrap();
    assert!(SongStore::open(&file(&d)).is_err());
    let old = restore_backup(&file(&d), &copy, "1").unwrap().unwrap();
    assert_eq!(fs::read(old).unwrap(), b"broken");
    let s = SongStore::open(&file(&d)).unwrap().store;
    assert_eq!(s.song(a.id).unwrap().song, a);
    s.close().unwrap();

    // A bad copy changes nothing.
    let bad = d.path().join("bad");
    fs::write(&bad, "nope").unwrap();
    assert!(restore_backup(&file(&d), &bad, "2").is_err());

    // Power went between moving the old library away and moving the copy in.
    fs::copy(&copy, d.path().join("songs.sqlite3.restoring")).unwrap();
    set_aside(&file(&d), "3").unwrap().unwrap();
    let o = SongStore::open(&file(&d)).unwrap();
    assert!(!o.created);
    o.store.song(a.id).unwrap();
}

// --- import and export ---

fn hymns(json: &str) -> Incoming {
    book("Test Hymns", "TH", json)
}

fn book(name: &str, code: &str, json: &str) -> Incoming {
    let o = ReadOptions {
        book: Some(Book {
            name: name.into(),
            code: code.into(),
        }),
        ..ReadOptions::default()
    };
    incoming("b.json", json.as_bytes(), &o)
}

fn incoming(name: &str, bytes: &[u8], o: &ReadOptions) -> Incoming {
    let files = vec![SourceFile {
        name: name.into(),
        bytes: bytes.to_vec(),
    }];
    read_files(
        &Sources {
            files,
            skipped: vec![],
        },
        o,
    )
    .unwrap()
}

fn hymn_json(list: &[(u32, &str, &str)]) -> String {
    let hymns: HashMap<String, serde_json::Value> = list
        .iter()
        .map(|(n, title, words)| {
            let h = serde_json::json!({"number": n.to_string(), "title": title, "chorus": "Ring, ring",
                "verses": [words, format!("{words} again")], "category": "bells"});
            (n.to_string(), h)
        })
        .collect();
    serde_json::json!({"hymns": hymns, "categories": {}}).to_string()
}

#[test]
fn importing_a_book_again_updates_it() {
    let (_d, mut s) = setup();
    let first = hymn_json(&[
        (1, "One", "Old bell"),
        (2, "Two", "Tall tower"),
        (3, "Three", "Deep well"),
    ]);
    let r = s.import(hymns(&first), &Choices::default()).unwrap();
    assert_eq!(r.summary(), "Imported 3 songs");
    assert_eq!(s.libraries().unwrap()[0].songs, 3);
    let q = |s: &SongStore, t: &str| {
        s.search(&Query::new(t))
            .hits
            .iter()
            .map(|h| h.song)
            .collect::<Vec<_>>()
    };
    let two = q(&s, "TH 2")[0];
    assert_eq!(q(&s, "th2"), [two]);

    // The operator edits hymn 2 and uses hymn 1 in a playlist.
    let mut edited = s.song(two).unwrap().song;
    edited.set_lyrics("[Verse 1]\nMy own words", 2);
    s.save_song(&edited, 1).unwrap();
    let one = q(&s, "TH 1")[0];
    let p = s.create_playlist("P", None).unwrap();
    s.add_song_entry(p, one, None, None).unwrap();

    // Same file, code typed in lower case: nothing to do, and nothing to ask about hymn 1 or 3.
    let r = s
        .import(book("Test Hymns", "th", &first), &Choices::default())
        .unwrap();
    assert_eq!(
        (r.unchanged, r.added.len(), r.updated.len()),
        (3, 0, 0),
        "{r:?}"
    );

    // A corrected file: 1 changes, 2 is asked about, 3 is the same, 4 is new.
    let second = hymn_json(&[
        (1, "One", "New bell"),
        (2, "Two", "Taller tower"),
        (3, "Three", "Deep well"),
        (4, "Four", "Low gate"),
    ]);
    let standing = s.review(&hymns(&second)).unwrap();
    assert_eq!(
        standing,
        [
            Standing::Update(one),
            Standing::Ask(Question::EditedHere(two)),
            Standing::Unchanged(q(&s, "TH 3")[0]),
            Standing::New
        ]
    );
    let r = s.import(hymns(&second), &Choices::default()).unwrap();
    assert_eq!(
        r.summary(),
        "Imported 2 songs · 1 already up to date · Skipped 1"
    );
    assert_eq!(r.skipped[0].reason, SkipReason::NeedsAnswer);
    assert_eq!(s.song(two).unwrap().song, edited);
    assert_eq!(s.song(one).unwrap().revision, 2);
    assert_eq!(s.libraries().unwrap()[0].songs, 4);
    let entry = &s.playlist(p).unwrap().entries[0].item;
    let EntryItem::Song {
        arrangement,
        arrangement_changed,
        ..
    } = entry
    else {
        panic!()
    };
    assert!(!arrangement_changed);
    assert!(
        s.song(one)
            .unwrap()
            .song
            .arrangement(*arrangement)
            .is_some()
    );

    // Keep both: the copy cannot have the number. Then replace.
    let r = s
        .import(hymns(&second), &Choices::all(Choice::KeepBoth))
        .unwrap();
    assert_eq!(r.added[0].notes, [Note::NumberDropped]);
    assert_eq!(s.song(two).unwrap().song, edited);
    let each = Choices {
        for_all: Some(Choice::Skip),
        each: HashMap::from([(1, Choice::Replace)]),
    };
    s.import(hymns(&second), &each).unwrap();
    let now = s.song(two).unwrap();
    assert_eq!(
        (now.revision, now.song.edited_since_import()),
        (3, Some(false))
    );
    assert_eq!(
        s.song_at(two, 2).unwrap(),
        edited,
        "the edit is in the history"
    );
}

#[test]
fn books_share_numbers_but_not_songs() {
    let (_d, mut s) = setup();
    for (name, code) in [("Test Hymns", "TH"), ("Other Hymns", "OH")] {
        let j = hymn_json(&[(202, "Same Name", "Old bell")]);
        let r = s.import(book(name, code, &j), &Choices::default()).unwrap();
        assert_eq!(r.added.len(), 1);
    }
    let books: Vec<_> = s
        .search(&Query::new("202"))
        .hits
        .into_iter()
        .map(|h| h.book.unwrap())
        .collect();
    assert_eq!(books.len(), 2);
    assert!(books.contains(&"Other Hymns".to_owned()));
    let clash = s.import(
        book("Test Hymns", "ZZ", &hymn_json(&[(1, "x", "y")])),
        &Choices::default(),
    );
    assert!(matches!(clash, Err(StoreError::NameTaken)));
    assert_eq!(s.search(&Query::new("")).total, 2);
}

#[test]
fn same_titles_ask() {
    let (_d, mut s) = setup();
    let a = song("Harbour", "Old words");
    s.save_song(&a, 0).unwrap();
    let new = || incoming("harbour.txt", b"Fresh words\nhere", &ReadOptions::default());
    assert_eq!(
        s.review(&new()).unwrap(),
        [Standing::Ask(Question::SameTitle(vec![a.id]))]
    );
    let r = s.import(new(), &Choices::all(Choice::Skip)).unwrap();
    assert_eq!(r.skipped[0].reason, SkipReason::Chosen);
    s.import(new(), &Choices::all(Choice::KeepBoth)).unwrap();
    assert_eq!(s.songs_with_title("harbour").len(), 2);
    s.delete_song(
        *s.songs_with_title("harbour")
            .iter()
            .find(|i| **i != a.id)
            .unwrap(),
        None,
    )
    .unwrap();
    // Two files with one title: the second must not overwrite the first.
    let mut two = new();
    two.songs.extend(new().songs);
    let r = s.import(two, &Choices::all(Choice::Replace)).unwrap();
    assert_eq!((r.updated.len(), r.added.len()), (1, 1));
    assert_eq!(s.song(a.id).unwrap().revision, 2);
}

#[test]
fn an_archive_recreates_everything_elsewhere() {
    let (_d, mut s) = setup();
    s.import(
        hymns(&hymn_json(&[
            (1, "One", "Old bell"),
            (2, "Two", "Tall tower"),
        ])),
        &Choices::default(),
    )
    .unwrap();
    let mut a = song("Kite", "[Verse 1]\nLa\n[Chorus]\nLi");
    let short: ArrangementId = a.add_arrangement("Short").unwrap();
    let verse = a.groups()[0].id;
    a.set_order(short, &[verse]).unwrap();
    s.save_song(&a, 0).unwrap();
    let lib = s.libraries().unwrap()[0].id;
    let p = s.create_playlist("Sunday", Some(lib)).unwrap();
    s.add_text_entry(p, text("Welcome"), None).unwrap();
    let e = s.add_song_entry(p, a.id, Some(short), None).unwrap();
    s.set_entry_theme(p, e, Some("night".into())).unwrap();
    let theme = Asset {
        name: "night.json".into(),
        bytes: b"{}".to_vec(),
    };
    let bytes = s
        .export(&[], &[p], &[lib], std::slice::from_ref(&theme))
        .unwrap();
    let escape = Asset {
        name: "../x".into(),
        bytes: vec![],
    };
    assert!(s.export(&[], &[p], &[], &[escape]).is_err());

    let read = || incoming("x.rhemasongs", &bytes, &ReadOptions::default());
    assert_eq!(read().assets, [theme]);
    let (_d2, mut t) = setup();
    let r = t.import(read(), &Choices::default()).unwrap();
    assert_eq!(r.added.len(), 3);
    assert_eq!(t.song(a.id).unwrap().song, a);
    let l = &t.libraries().unwrap()[0];
    assert_eq!((l.code.as_deref(), l.songs), (Some("TH"), 2));
    let there = t.playlist(r.playlists[0]).unwrap();
    assert_eq!(there.info.library, Some(l.id));
    let shape = |s: &SongStore, p| -> Vec<_> {
        let run = s.run_playlist(p).unwrap();
        run.into_iter().map(|r| r.key.place).collect()
    };
    assert_eq!(shape(&s, p), shape(&t, r.playlists[0]));
    assert_eq!(there.entries[1].theme.as_deref(), Some("night"));
    // Again: no copies of songs. The hymns are still known as unedited.
    let r = t.import(read(), &Choices::default()).unwrap();
    assert_eq!((r.unchanged, r.added.len()), (3, 0));

    // Into a library where the same title is another song: the playlist follows the choice.
    for (choice, count) in [(Choice::Skip, 1), (Choice::KeepBoth, 2)] {
        let (_d3, mut u) = setup();
        let own = song("Kite", "Mine");
        u.save_song(&own, 0).unwrap();
        let r = u.import(read(), &Choices::all(choice)).unwrap();
        assert_eq!(u.songs_with_title("kite").len(), count);
        let e = &u.playlist(r.playlists[0]).unwrap().entries[1];
        let EntryItem::Song { song, .. } = e.item else {
            panic!()
        };
        assert_eq!(song == own.id, choice == Choice::Skip);
    }
}

#[test]
fn a_song_whose_number_changed_here_does_not_stop_an_archive() {
    let (_d, mut s) = setup();
    s.import(
        hymns(&hymn_json(&[(1, "One", "Old bell")])),
        &Choices::default(),
    )
    .unwrap();
    let id = s.search(&Query::new("TH 1")).hits[0].song;
    let bytes = s.export(&[id], &[], &[], &[]).unwrap();
    let mut moved = s.song(id).unwrap().song;
    moved.credits.hymn = None;
    s.save_song(&moved, 1).unwrap();
    for choice in [None, Some(Choice::KeepBoth), Some(Choice::Replace)] {
        let c = Choices {
            for_all: choice,
            each: HashMap::new(),
        };
        s.import(incoming("x", &bytes, &ReadOptions::default()), &c)
            .unwrap();
    }
}

#[test]
fn a_failed_import_saves_nothing() {
    let (d, mut s) = setup();
    let mut i = hymns(&hymn_json(&[(1, "One", "Old bell")]));
    i.playlists.push(crate::exchange::BundlePlaylist {
        name: String::new(),
        library: None,
        entries: vec![],
    });
    assert!(matches!(
        s.import(i, &Choices::default()),
        Err(StoreError::BadName)
    ));
    assert_eq!(s.search(&Query::new("")).total, 0);
    let s = reopen(&d, s);
    assert_eq!(
        (
            s.search(&Query::new("")).total,
            s.libraries().unwrap().len()
        ),
        (0, 0)
    );
}

#[test]
fn a_thousand_hymns_in_one_go() {
    let (_d, mut s) = setup();
    let list: Vec<_> = (1..=1000)
        .map(|n| (n, "Bell", "Old bell over the bay"))
        .collect();
    let i = hymns(&hymn_json(&list));
    let t = Instant::now();
    let r = s.import(i, &Choices::default()).unwrap();
    println!("saved 1,000 hymns in {:?}", t.elapsed());
    assert_eq!((r.added.len(), r.skipped.len()), (1000, 0));
    assert!(t.elapsed() < Duration::from_secs(20));
}
