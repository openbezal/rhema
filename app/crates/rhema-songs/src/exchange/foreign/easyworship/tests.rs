//! Sample files are built here, with words written for these tests.

use std::io::{Cursor, Write};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use zip::write::SimpleFileOptions;

use super::old::inflate;
use super::*;
use crate::exchange::{Format, SourceFile, Sources, load_paths, read_files, recognise};
use crate::model::Song;

const RIVER: &str = r"{\rtf1\ansi\deff0\sdeasyworship2 {\fonttbl{\f0 Tahoma;}}{\colortbl;}{\pard\qc{\*\sdasfactor 1}\plain\fs48 Verse 1\par The river runs\par beside the road\par\par Slide 2\par and turns at dawn\par\par}{\pard Pre-Chorus\par We hear it\par\par Chorus (2x)\par Sing, river, sing\par\par Verse 2\par The road runs on\par\par Chorus\par Sing, river, sing\par}}";
/// "Ọ̀nà ọ́ ẹ rere", most letters as `\u` with a stand-in.
const YORUBA: &str = r"{\rtf1\ansi\ansicpg1252 \u7884?\u768?n\'e0 \u7885?\u769? \u7865? rere\par}";

fn rtf_of(words: &str) -> String {
    format!(r"{{\rtf1\ansi {}}}", words.replace('\n', r"\par "))
}

fn read_all(files: Vec<(&str, Vec<u8>)>) -> Incoming {
    let files = files
        .into_iter()
        .map(|(name, bytes)| SourceFile {
            name: name.into(),
            bytes,
        })
        .collect();
    let sources = Sources {
        files,
        skipped: Vec::new(),
    };
    read_files(&sources, &ReadOptions::default()).unwrap()
}

fn words(s: &Song, group: &str) -> String {
    let g = s.groups().iter().find(|g| g.name == group).unwrap();
    let slides: Vec<_> = g.slides.iter().map(|s| s.lines.join("/")).collect();
    slides.join("|")
}

fn order(s: &Song) -> Vec<&str> {
    let a = s.arrangement(s.default_arrangement()).unwrap();
    a.items
        .iter()
        .map(|o| s.group(o.group).unwrap().name.as_str())
        .collect()
}

fn skipped(i: &Incoming) -> Vec<(Option<&str>, &SkipReason)> {
    i.skipped
        .iter()
        .map(|s| (s.title.as_deref(), &s.reason))
        .collect()
}

fn check_river(s: &Song) {
    assert_eq!(s.title, "River Song");
    assert_eq!(
        order(s),
        ["Verse 1", "Pre-Chorus", "Chorus", "Verse 2", "Chorus"]
    );
    assert_eq!(
        words(s, "Verse 1"),
        "The river runs/Beside the road|And turns at dawn"
    );
    assert_eq!(words(s, "Chorus"), "Sing, river, sing");
    let c = &s.credits;
    assert_eq!(c.authors, ["Ada Obi", "Femi Cole"]);
    assert_eq!(c.copyright.as_deref(), Some("2020 Test Songs"));
    assert_eq!(c.publisher.as_deref(), Some("Harbour House"));
    assert_eq!(c.ccli_number.as_deref(), Some("7654321"));
}

/// A database built by `fill`, as the bytes of its file, with EasyWorship's collation.
fn database(fill: impl FnOnce(&Connection)) -> Vec<u8> {
    let file = tempfile::NamedTempFile::new().unwrap();
    let db = Connection::open(file.path()).unwrap();
    fill(&db);
    // SQLite will not write a collation it does not have, so its name is put in afterwards.
    db.execute_batch(
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_master SET sql = replace(sql, 'NOCASE', 'UTF8_U_CI');",
    )
    .unwrap();
    drop(db);
    std::fs::read(file.path()).unwrap()
}

fn songs_db() -> Vec<u8> {
    database(|db| {
        db.execute_batch(
            "CREATE TABLE song (rowid INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
               title TEXT COLLATE NOCASE, author TEXT COLLATE NOCASE,
               copyright TEXT COLLATE NOCASE, administrator TEXT COLLATE NOCASE,
               reference_number TEXT, vendor_id INTEGER);
             CREATE INDEX song_title ON song (title);
             INSERT INTO song VALUES
               (3, 'River Song', 'Ada Obi / Femi Cole', '© 2020 Test Songs', 'Harbour House', '12', 7654321),
               (5, 'Ọ̀nà', NULL, NULL, NULL, '1234567', 0),
               (8, 'Silent', '', '', '', '12', 1),
               (9, 'Broken', '', '', '', '', NULL),
               (10, 'Huge', '', '', '', '', NULL),
               (11, 'Plain', '', '', '', '12', 'Test Book');",
        )
        .unwrap();
    })
}

fn words_db() -> Vec<u8> {
    database(|db| {
        db.execute_batch(
            "CREATE TABLE word (rowid INTEGER PRIMARY KEY AUTOINCREMENT, song_id INTEGER,
               words TEXT COLLATE NOCASE);
             CREATE INDEX word_song ON word (song_id);",
        )
        .unwrap();
        let put = "INSERT INTO word (song_id, words) VALUES (?1, ?2)";
        db.execute(put, (5, YORUBA.as_bytes())).unwrap();
        db.execute(put, (3, RIVER)).unwrap();
        db.execute(put, (9, &[0xffu8, 0, 1][..])).unwrap();
        db.execute(put, (10, "x".repeat(MAX_WORDS + 1))).unwrap();
        db.execute(put, (11, "Plain words here")).unwrap();
    })
}

fn check_database(i: &Incoming) {
    let titles: Vec<_> = i.songs.iter().map(|s| s.song.title.as_str()).collect();
    assert_eq!(titles, ["River Song", "Ọ̀nà", "Plain"]);
    check_river(&i.songs[0].song);
    let yoruba = &i.songs[1].song;
    assert_eq!(
        words(yoruba, "Lyrics"),
        "\u{1ecc}\u{300}n\u{e0} \u{1ecd}\u{301} \u{1eb9} rere"
    );
    assert_eq!(yoruba.credits.ccli_number.as_deref(), Some("1234567"));
    assert_eq!(i.songs[2].song.credits.ccli_number, None);
    assert_eq!(
        skipped(i),
        [
            (Some("Silent"), &SkipReason::NoWords),
            (Some("Broken"), &damaged()),
            (Some("Huge"), &SkipReason::TooLarge),
        ]
    );
}

#[test]
fn reads_the_database_in_either_order() {
    let (s, w) = (songs_db(), words_db());
    check_database(&read_all(vec![
        ("Songs.db", s.clone()),
        ("SongWords.db", w.clone()),
    ]));
    check_database(&read_all(vec![
        ("SongWords.db", w.clone()),
        ("Songs.db", s.clone()),
    ]));
    let i = read_all(vec![("Songs.db", s)]);
    assert!(i.songs.is_empty());
    assert_eq!(skipped(&i), [(None, &SkipReason::NeedsSongWords)]);
    let i = read_all(vec![("SongWords.db", w)]);
    assert_eq!(skipped(&i), [(None, &SkipReason::NeedsSongs)]);
}

#[test]
fn finds_the_other_half_and_the_folder() {
    let top = tempfile::tempdir().unwrap();
    let data = top
        .path()
        .join("Softouch/EasyWorship/Default/v6.1/Databases/Data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("Songs.db"), songs_db()).unwrap();
    let read = |path| read_files(&load_paths(&[path]), &ReadOptions::default()).unwrap();
    let i = read(data.join("Songs.db"));
    assert_eq!(skipped(&i), [(None, &SkipReason::NeedsSongWords)]);
    std::fs::write(data.join("SongWords.db"), words_db()).unwrap();
    check_database(&read(data.join("Songs.db")));
    check_database(&read(data.join("SongWords.db")));
    check_database(&read(data.clone()));
    check_database(&read(top.path().join("Softouch")));
}

#[test]
fn an_early_database_without_the_optional_columns() {
    let songs = database(|db| {
        db.execute_batch(
            "CREATE TABLE song (title TEXT, author TEXT, copyright TEXT);
             INSERT INTO song VALUES ('Hill', 'Ada Obi', '');",
        )
        .unwrap();
    });
    let words_file = database(|db| {
        db.execute_batch("CREATE TABLE word (song_id, words)")
            .unwrap();
        db.execute(
            "INSERT INTO word VALUES (1, ?1)",
            [rtf_of("Over the hill\nwe go")],
        )
        .unwrap();
    });
    let i = read_all(vec![("Songs.db", songs), ("SongWords.db", words_file)]);
    assert_eq!(words(&i.songs[0].song, "Lyrics"), "Over the hill/We go");
    assert_eq!(i.songs[0].song.credits.ccli_number, None);
}

#[test]
fn headings_become_parts() {
    let get = |text: &str| {
        let mut out = Incoming::default();
        let parts = part(rtf_of(text).as_bytes()).map(|p| vec![p]);
        let song = Draft {
            title: "T".into(),
            ..Draft::default()
        };
        add(song, parts, "x", &ReadOptions::default(), &mut out);
        out.songs.remove(0).song
    };
    let s = get("Slide 1\nOne road\n\nSLIDE 2:\nTwo roads\n\nSlide by slide\nSlide 9 times");
    assert_eq!(order(&s), ["Lyrics"]);
    assert_eq!(
        words(&s, "Lyrics"),
        "One road|Two roads|Slide by slide/Slide 9 times"
    );
    let s = get(
        "verse 1 (2x)\nOne road\n\nBridge\n(3x)\nTwo roads\n\nTag x2\nHome\n\nMen only\nWe walk",
    );
    // A name nobody knows stays with the words, where the operator sees it.
    assert_eq!(order(&s), ["Verse 1", "Bridge", "Tag"]);
    assert_eq!(words(&s, "Tag"), "Home|Men only/We walk");
}

fn main_db() -> Vec<u8> {
    database(|db| {
        db.execute_batch(
            "CREATE TABLE presentation (rowid INTEGER PRIMARY KEY, presentation_type INTEGER,
               title TEXT COLLATE NOCASE, author TEXT, copyright TEXT, administrator TEXT,
               reference_number TEXT, order_index INTEGER);
             CREATE TABLE slide (rowid INTEGER PRIMARY KEY, presentation_id INTEGER, order_index INTEGER);
             CREATE TABLE element (rowid INTEGER PRIMARY KEY, slide_id INTEGER, element_type INTEGER,
               element_style_type INTEGER, foreground_resource_id INTEGER);
             CREATE TABLE resource_text (rowid INTEGER PRIMARY KEY, resource_id INTEGER, rtf TEXT);
             INSERT INTO presentation VALUES
               (1, 6, 'River Song', 'Ada Obi, Femi Cole', '© 2020 Test Songs', 'Harbour House', '7654321 ', 0),
               (2, 1, 'A reading', '', '', '', '', 1),
               (3, 6, 'Silent', '', '', '', '', 4),
               (4, 6, 'Ọ̀nà', '', '', '', 'Test Book', 2),
               (5, 6, 'Broken', '', '', '', '', 3);",
        )
        .unwrap();
        // Kept out of order; the slide's place decides.
        let slides = [
            (1, 4, rtf_of("Chorus\nSing, river, sing")),
            (1, 0, rtf_of("Verse 1\nThe river runs\nbeside the road")),
            (1, 1, rtf_of("Slide 2\nand turns at dawn")),
            (1, 2, rtf_of("Pre-Chorus\nWe hear it")),
            (1, 3, rtf_of("Verse 2\nThe road runs on")),
            (2, 0, rtf_of("Not a song")),
            (4, 0, YORUBA.to_owned()),
            (5, 0, "{\\rtf1 ".repeat(500)),
        ];
        for (n, (song, place, text)) in (1i64..).zip(slides) {
            // The river's chorus is also shown before verse 2.
            let place = if n == 5 { 5 } else { place };
            db.execute("INSERT INTO slide VALUES (?1, ?2, ?3)", (n, song, place))
                .unwrap();
            for (kind, style, resource) in [(6, 4, n + 100), (6, 3, n + 200), (1, 4, n + 300)] {
                db.execute(
                    "INSERT INTO element (slide_id, element_type, element_style_type,
                       foreground_resource_id) VALUES (?1, ?2, ?3, ?4)",
                    (n, kind, style, resource),
                )
                .unwrap();
            }
            let put = "INSERT INTO resource_text (resource_id, rtf) VALUES (?1, ?2)";
            db.execute(put, (n + 100, text)).unwrap();
            db.execute(put, (n + 200, rtf_of("A label"))).unwrap();
        }
        db.execute_batch(
            "INSERT INTO slide VALUES (90, 1, 9);
             INSERT INTO element VALUES (900, 90, 6, 4, 101);",
        )
        .unwrap();
    })
}

/// A zip whose checksum of `main.db` is wrong, as EasyWorship writes it.
fn schedule_zip(db: &[u8], method: zip::CompressionMethod) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file(
        "main.db",
        SimpleFileOptions::default().compression_method(method),
    )
    .unwrap();
    z.write_all(db).unwrap();
    let mut bytes = z.finish().unwrap().into_inner();
    let listed = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    bytes[14] ^= 0xff;
    bytes[listed + 16] ^= 0xff;
    bytes
}

#[test]
fn reads_a_schedule() {
    let db = main_db();
    for method in [
        zip::CompressionMethod::Stored,
        zip::CompressionMethod::Deflated,
    ] {
        let zip = schedule_zip(&db, method);
        assert!(unzip(&zip, "main.db", MAX_BUNDLE, true).is_err());
        let i = read_all(vec![("Sunday.ewsx", zip)]);
        let titles: Vec<_> = i.songs.iter().map(|s| s.song.title.as_str()).collect();
        assert_eq!(titles, ["River Song", "Ọ̀nà"]);
        check_river(&i.songs[0].song);
        assert_eq!(
            skipped(&i),
            [
                (Some("Broken"), &damaged()),
                (Some("Silent"), &SkipReason::NoWords),
            ]
        );
    }
}

/// An `.ews` file: header, entries, then the words they point at.
fn old_schedule(
    version: &str,
    start: usize,
    length: usize,
    songs: &[(&str, i32, &[u8])],
) -> Vec<u8> {
    let mut out = format!("EasyWorship Schedule File Version{version:>5}").into_bytes();
    assert_eq!(out.len(), 38);
    out.resize(start, 0);
    out.extend((songs.len() as i32).to_le_bytes());
    out.extend((length as u16).to_le_bytes());
    let mut content = Vec::new();
    for (title, kind, words) in songs {
        let mut e = vec![0; length];
        let mut put = |at: usize, b: &[u8]| {
            if let Some(to) = e.get_mut(at..at + b.len()) {
                to.copy_from_slice(b);
            }
        };
        put(0, &encoding_rs::WINDOWS_1252.encode(title).0);
        put(307, b"Ada Obi & Femi Cole");
        put(358, b"\xa9 2020 Test Songs");
        put(459, b"Harbour House");
        put(1410, b"7654321");
        let at = start + 6 + length * songs.len() + content.len();
        put(800, &(at as i32).to_le_bytes());
        put(820, &kind.to_le_bytes());
        out.extend(&e);
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(words).unwrap();
        let packed = z.finish().unwrap();
        content.extend((packed.len() as i32 + 10).to_le_bytes());
        content.extend(&packed);
        content.extend([0x51, 0x4b, 3, 4]);
        content.extend((words.len() as i32).to_le_bytes());
        content.extend([8, 0]);
    }
    out.extend(content);
    out
}

fn old_sample(version: &str, start: usize, length: usize) -> Vec<u8> {
    old_schedule(
        version,
        start,
        length,
        &[
            ("River Song", 1, RIVER.as_bytes()),
            ("A reading", 2, b"{\\rtf1 Not a song}"),
            ("Caf\u{e9} \u{2019}Hymn\u{2019}", 1, YORUBA.as_bytes()),
            ("Silent", 1, b"{\\rtf1 \\par}"),
        ],
    )
}

#[test]
fn reads_old_schedules() {
    for (version, start, length) in [("5", 56, 1816), ("3", 48, 1528), ("1.6", 40, 848)] {
        let bytes = old_sample(version, start, length);
        let i = read_all(vec![("Sunday.ews", bytes)]);
        let titles: Vec<_> = i.songs.iter().map(|s| s.song.title.as_str()).collect();
        assert_eq!(titles, ["River Song", "Caf\u{e9} \u{2019}Hymn\u{2019}"]);
        if version == "1.6" {
            assert_eq!(i.songs[0].song.credits.ccli_number, None);
        } else {
            check_river(&i.songs[0].song);
        }
        assert_eq!(skipped(&i), [(Some("Silent"), &SkipReason::NoWords)]);
    }
    let i = read_all(vec![("New.ews", old_sample("7", 56, 1816))]);
    assert!(matches!(i.skipped[0].reason, SkipReason::Unreadable(_)));
}

#[test]
fn words_that_unpack_without_end_are_refused() {
    let big = vec![b'x'; MAX_WORDS + 1];
    let songs: &[(&str, i32, &[u8])] = &[("Bomb", 1, &big), ("River Song", 1, RIVER.as_bytes())];
    let i = read_all(vec![("a.ews", old_schedule("5", 56, 1816, songs))]);
    assert_eq!(skipped(&i), [(Some("Bomb"), &SkipReason::TooLarge)]);
    check_river(&i.songs[0].song);
    // Every song's words count, even when they are the same bytes in the file.
    let one = old_schedule("5", 56, 1816, &[("One", 1, &big[..100])]);
    let mut room = 150;
    assert!(inflate(&one, 62 + 1816, &mut room).is_ok());
    assert_eq!(
        inflate(&one, 62 + 1816, &mut room),
        Err(SkipReason::TooLarge)
    );
}

#[test]
fn a_file_without_songs_says_so() {
    let bytes = old_schedule("5", 56, 1816, &[("A reading", 2, b"x")]);
    let i = read_all(vec![("a.ews", bytes)]);
    assert_eq!(skipped(&i), [(None, &SkipReason::NoWords)]);
}

/// Small repeatable random numbers.
fn random(seed: &mut u32) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as usize
}

fn spoil(bytes: &[u8], from: usize, seed: &mut u32) -> Vec<u8> {
    let mut bad = bytes.to_vec();
    for _ in 0..1 + random(seed) % 8 {
        let at = from + random(seed) % (bad.len() - from);
        bad[at] = random(seed) as u8;
    }
    bad
}

#[test]
fn a_cut_old_schedule_never_panics() {
    let whole = old_sample("5", 56, 1816);
    for n in 0..whole.len() {
        let mut out = Incoming::default();
        let read = read_old_schedule(&whole[..n], "a.ews", &ReadOptions::default(), &mut out);
        assert!(read.is_err() || !out.skipped.is_empty(), "{n}");
    }
}

#[test]
fn damaged_files_never_panic() {
    let mut seed = 0x2545_f491;
    let old = old_sample("5", 56, 1816);
    for _ in 0..400 {
        read_all(vec![("a.ews", spoil(&old, 38, &mut seed))]);
    }
    // Damage where the numbers are, not only among the padding.
    for at in (56..62).chain([800, 801, 802, 803, 820].map(|n| n + 62)) {
        for v in [0, 1, 0x7f, 0x80, 0xff] {
            let mut bad = old.clone();
            bad[at] = v;
            read_all(vec![("a.ews", bad)]);
        }
    }
    let (songs, words) = (
        songs_db(),
        database(|db| {
            db.execute_batch("CREATE TABLE word (song_id INTEGER, words TEXT)")
                .unwrap();
            db.execute("INSERT INTO word VALUES (3, ?1)", [RIVER])
                .unwrap();
        }),
    );
    let main = main_db();
    for _ in 0..200 {
        read_all(vec![
            ("Songs.db", spoil(&songs, 16, &mut seed)),
            ("SongWords.db", spoil(&words, 16, &mut seed)),
        ]);
        let db = spoil(&main, 16, &mut seed);
        let zip = schedule_zip(&db, zip::CompressionMethod::Stored);
        read_all(vec![("a.ewsx", zip.clone())]);
        read_all(vec![("a.ewsx", spoil(&zip, 4, &mut seed))]);
    }
    for n in (0..main.len()).step_by(97) {
        let zip = schedule_zip(&main[..n], zip::CompressionMethod::Stored);
        read_all(vec![("a.ewsx", zip)]);
        read_all(vec![
            ("Songs.db", songs[..n.min(songs.len())].to_vec()),
            ("SongWords.db", words.clone()),
        ]);
    }
}

#[test]
fn files_are_known_by_their_content() {
    let zip = schedule_zip(&main_db(), zip::CompressionMethod::Deflated);
    for bytes in [songs_db(), words_db(), zip, old_sample("3", 48, 1528)] {
        let name = "file".into();
        assert_eq!(
            recognise(&SourceFile { name, bytes }),
            Some(Format::EasyWorship)
        );
    }
}

#[test]
fn the_2009_database_has_its_own_reason() {
    let mut titles = vec![0; 2048];
    titles[..5].copy_from_slice(&[0x63, 4, 0, 8, 0]);
    titles[600..619].copy_from_slice(b"Title\0Author\0Words\0");
    let texts = vec![0, 1, 0, 1, 0, 0x82, 0x73, 2, 0, 0x29];
    let i = read_all(vec![("Songs.DB", titles), ("Songs.MB", texts)]);
    assert!(i.songs.is_empty() && i.skipped.len() == 2);
    for s in i.skipped {
        assert!(s.reason.to_string().contains("EasyWorship 2009"));
    }
}

/// Files made by EasyWorship itself, which are not ours to keep here. Prints no words.
/// `RHEMA_SONG_SAMPLES=<folder> cargo test -p rhema-songs real_files -- --ignored --nocapture`
#[test]
#[ignore = "needs a folder of real files in RHEMA_SONG_SAMPLES"]
fn real_files() {
    let folder = std::path::PathBuf::from(std::env::var_os("RHEMA_SONG_SAMPLES").unwrap())
        .join("easyworship");
    let mut lost = Vec::new();
    // The database has one title without words. The lines are each part once, counted by hand.
    for (path, songs, skips, lines) in [
        ("ew6", 3, 1, 60),
        ("ew6/Databases/Data/Songs.db", 3, 1, 60),
        ("test1.ewsx", 1, 0, 28),
        ("test1.ews", 1, 0, 28),
        ("Songs.DB", 0, 1, 0),
        ("Songs.MB", 0, 1, 0),
    ] {
        let i = read_files(&load_paths(&[folder.join(path)]), &ReadOptions::default()).unwrap();
        println!("{path}: {} songs", i.songs.len());
        for s in &i.skipped {
            println!("  left out {} {:?}: {}", s.source, s.title, s.reason);
        }
        let mut kept = 0;
        for s in &i.songs {
            let (c, groups) = (&s.song.credits, s.song.groups());
            println!(
                "  {} | {:?} | {:?} | {:?}",
                s.song.title, c.authors, c.rights, c.ccli_number
            );
            println!("    sung {:?}", order(&s.song));
            for g in groups {
                let lines: usize = g.slides.iter().map(|s| s.lines.len()).sum();
                println!("    {}: {lines} lines", g.name);
                kept += lines;
            }
            println!("    removed {:?}, notes {:?}", s.removed.len(), s.notes);
            lost.extend(s.removed.iter().map(|r| (path, r.line, r.why)));
        }
        assert_eq!((i.songs.len(), i.skipped.len()), (songs, skips), "{path}");
        assert_eq!(kept, lines, "{path}");
    }
    assert!(lost.is_empty(), "{lost:?}");
}
