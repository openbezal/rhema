//! All words here were written for these tests.

use std::io::{Cursor, Write};

use serde_json::json;

use super::*;
use crate::model::Song;
use crate::parse::Why;

fn file(name: &str, text: &str) -> SourceFile {
    SourceFile {
        name: name.into(),
        bytes: text.as_bytes().to_vec(),
    }
}

fn sources(files: Vec<SourceFile>) -> Sources {
    Sources {
        files,
        skipped: Vec::new(),
    }
}

fn book() -> ReadOptions {
    ReadOptions {
        book: Some(Book {
            name: "Test Hymns".into(),
            code: "TH".into(),
        }),
        ..ReadOptions::default()
    }
}

fn read(name: &str, text: &str, o: &ReadOptions) -> Incoming {
    read_files(&sources(vec![file(name, text)]), o).unwrap()
}

fn plain(name: &str, text: &str) -> Incoming {
    read(name, text, &ReadOptions::default())
}

/// The default arrangement as group names.
fn order(s: &Song) -> Vec<&str> {
    let a = s.arrangement(s.default_arrangement()).unwrap();
    a.items
        .iter()
        .map(|o| s.group(o.group).unwrap().name.as_str())
        .collect()
}

fn words(s: &Song, group: &str) -> String {
    let g = s.groups().iter().find(|g| g.name == group).unwrap();
    let slides: Vec<_> = g.slides.iter().map(|s| s.lines.join("/")).collect();
    slides.join("|")
}

fn number(s: &IncomingSong) -> &str {
    &s.song.credits.hymn.as_ref().unwrap().number
}

// --- plain text ---

#[test]
fn plain_text_titles() {
    let i = plain("a.txt", "Harbour Light\n\nCarry the lamp\nOver the bay\n");
    assert_eq!(i.songs[0].song.title, "Harbour Light");
    assert_eq!(i.songs[0].slide_count(), 1);
    let i = plain("Harbour_Light 2.txt", "Carry the lamp\nOver the bay");
    assert_eq!(i.songs[0].song.title, "Harbour Light 2");
    let i = plain("a.txt", "[Verse 1]\n\nCarry the lamp");
    assert_eq!(i.songs[0].song.title, "a");
    let i = plain("a.txt", "Title: Lamp\n[Chorus]\nCarry the lamp");
    assert_eq!(i.songs[0].song.title, "Lamp");
    assert_eq!(order(&i.songs[0].song), ["Chorus"]);
    let i = plain("only.txt", "One lone line");
    assert_eq!(i.songs[0].song.title, "only");
}

#[test]
fn text_encodings() {
    let utf16 = |t: &str, le: bool| -> Vec<u8> {
        let bom = std::iter::once(0xfeff_u16);
        bom.chain(t.encode_utf16())
            .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
            .collect()
    };
    let t = "Ọ̀nà wa\r\nlọ síwájú";
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend(t.bytes());
    for bytes in [t.as_bytes().to_vec(), bom, utf16(t, true), utf16(t, false)] {
        assert_eq!(super::text::decode(&bytes).unwrap(), t);
    }
    assert_eq!(
        super::text::decode(b"It\x92s caf\xe9").unwrap(),
        "It\u{2019}s caf\u{e9}"
    );
    assert!(super::text::decode(b"a\0b").is_err());
    assert!(super::text::decode(&[0xff, 0xfe, 0x00, 0xd8]).is_err());
}

// --- hymn books ---

fn map_book() -> String {
    json!({
        "hymns": {
            "2": {"number": "2", "title": "Second Lamp", "titleWithHymnNumber": "2 Second Lamp",
                  "chorus": false, "verses": ["Walk on \nwalk far", ""], "sound": "http://x.invalid/a.mid",
                  "category": "journey"},
            "1": {"number": "1", "title": "First Lamp", "chorus": "Shine, shine\nall night",
                  "verses": ["1. Oil is low\nfill it", "2. Wick is short\ntrim it", "4. Glass is dark\nclean it"],
                  "sound": "", "category": "light"},
            "5": {"number": 5, "title": "", "titleWithHymnNumber": "5 Fifth Lamp", "chorus": "",
                  "verses": ["Line one\n[Refrain]\nLine two"], "category": ""},
            "6": {"number": "6", "title": "Silent", "chorus": false, "verses": [], "category": "x"},
            "7": "nonsense"
        },
        "categories": {"light": [1, 2], "journey": ["2"], "odd": "text"}
    })
    .to_string()
}

#[test]
fn hymn_map() {
    let i = read("b.json", &map_book(), &book());
    let numbers: Vec<_> = i.songs.iter().map(number).collect();
    assert_eq!(numbers, ["1", "2", "5"]);
    assert_eq!(i.missing_numbers, [(3, 4)]);

    let one = &i.songs[0];
    assert_eq!(
        order(&one.song),
        [
            "Verse 1", "Chorus", "Verse 2", "Chorus", "Verse 3", "Chorus"
        ]
    );
    assert_eq!(words(&one.song, "Verse 3"), "Glass is dark/Clean it");
    assert_eq!(one.notes, [Note::VerseNumbersSkip { after: 2, next: 4 }]);
    let typed = one.removed.iter().filter(|r| r.why == Why::VerseNumber);
    assert_eq!(typed.count(), 3);
    assert_eq!(one.song.topics, ["light"]);
    assert_eq!(one.song.edited_since_import(), Some(false));

    let two = &i.songs[1];
    assert_eq!(words(&two.song, "Verse 1"), "Walk on/Walk far");
    assert_eq!(two.notes, [Note::EmptyPart("Verse 2".into())]);
    assert_eq!(two.song.topics, ["journey", "light"]);

    let five = &i.songs[2];
    assert_eq!(five.song.title, "Fifth Lamp");
    assert_eq!(words(&five.song, "Verse 1"), "Line one/Line two");
    assert_eq!(five.notes, [Note::RefrainMark("Verse 1".into())]);

    let why: Vec<_> = i.skipped.iter().map(|s| &s.reason).collect();
    assert_eq!(why, [&SkipReason::NoWords, &SkipReason::NoWords]);
    assert_eq!(i.flagged().count(), 3);
}

#[test]
fn hymn_list_keeps_the_written_order() {
    let chorus = json!({"type": "chorus", "content": "Ring the bell"});
    let text = json!({"version": 4, "lastUpdated": "x", "hymns": [
        {"id": 1, "number": "1", "title": "Bell", "category": "Praise and Worship", "author": "Ada Obi", "lyrics": [
            {"verse": 1, "type": "verse", "content": "Climb the stair"}, chorus,
            {"verse": 2, "type": "verse", "content": "Pull the rope"}, chorus,
            {"verse": 3, "type": "verse", "content": "Hear the town"}]},
        {"id": 2, "title": "Gate", "category": "Hymns", "lyrics": [
            {"verse": 1, "type": "verse", "content": "Open wide"},
            {"verse": 3, "type": "verse", "content": "Close it soft"},
            {"verse": 3, "type": "verse", "content": "Bar the door"}]},
        {"id": 2, "number": "002", "title": "Again", "lyrics": [{"type": "verse", "content": "Same"}]}
    ]})
    .to_string();
    let i = read("b.json", &text, &book());
    let bell = &i.songs[0].song;
    assert_eq!(
        order(bell),
        ["Verse 1", "Chorus", "Verse 2", "Chorus", "Verse 3"]
    );
    assert_eq!(bell.groups().len(), 4, "the chorus is stored once");
    assert_eq!(bell.credits.authors, ["Ada Obi"]);
    assert_eq!(bell.topics, ["Praise and Worship"]);
    let gate = &i.songs[1];
    assert!(gate.song.topics.is_empty());
    assert_eq!(order(&gate.song), ["Verse 1", "Verse 3", "Verse 4"]);
    assert_eq!(
        gate.notes,
        [
            Note::VerseNumbersSkip { after: 1, next: 3 },
            Note::VerseNumberTwice {
                number: 3,
                renamed: 4
            }
        ]
    );
    assert_eq!(i.skipped[0].reason, SkipReason::SameNumber("2".into()));
}

#[test]
fn numbered_files_as_one_book() {
    let one = "\u{feff}001 \u{2013} Reed Boat\r\n\r\n1\r\nPush from shore\r\nrow with me\r\n\r\nRefrain\r\nSteady, steady\r\n\r\n2\r\nWind is up\r\n";
    let four = "004 - Long Road\n\n1\nA\u{0301}b go\nb go\nc go\nd go\ne go\nf go\ng go\nh go\ni go\nj go\nk go\n\n3\nEnd of it\n[Refrain]\n";
    let bare = "005 - Empty\n\n1\n\n";
    let s = sources(vec![
        file("004.txt", four),
        file("001.txt", one),
        file("005.txt", bare),
        file("notes.txt", "Remember to call\nthe printer"),
    ]);
    assert_eq!(
        read_files(&s, &ReadOptions::default()),
        Err(ReadError::NeedsBook(Format::NumberedHymn))
    );
    let i = read_files(&s, &book()).unwrap();
    let reed = &i.songs[0];
    assert_eq!((number(reed), reed.song.title.as_str()), ("1", "Reed Boat"));
    assert_eq!(
        order(&reed.song),
        ["Verse 1", "Refrain", "Verse 2", "Refrain"]
    );
    assert_eq!(words(&reed.song, "Verse 1"), "Push from shore/Row with me");
    let road = &i.songs[1];
    assert_eq!(
        road.notes,
        [
            Note::VerseNumbersSkip { after: 1, next: 3 },
            Note::RefrainMark("Verse 3".into()),
            Note::LongPart {
                name: "Verse 1".into(),
                lines: 11
            }
        ]
    );
    assert_eq!(i.missing_numbers, [(2, 3)]);
    let why: Vec<_> = i
        .skipped
        .iter()
        .map(|s| (s.source.as_str(), &s.reason))
        .collect();
    assert_eq!(
        why,
        [
            ("005.txt", &SkipReason::NoWords),
            ("notes.txt", &SkipReason::NoNumber)
        ]
    );
}

fn labelled(copyright: &str, rest: &str) -> String {
    format!("Title:Tin Roof\nAuthor:\u{a9}\nCopyright:{copyright}\nCCLI:\nHymnal:Hymn 18\n{rest}")
}

#[test]
fn labelled_files() {
    let body = "PlayOrder:Verse 1,Chorus,Verse 2\n\n[Verse 1]\nRain is coming\n\nhear it fall\n\n[Chorus]\nDrum, drum\n\n[Verse 2]\nPuddles grow\n\n[Verse 2]\nBoots are wet\n";
    let i = read("777.txt", &labelled("Public Domain", body), &book());
    let s = &i.songs[0];
    assert_eq!((number(s), s.song.title.as_str()), ("18", "Tin Roof"));
    assert!(s.song.credits.authors.is_empty());
    assert_eq!(s.rights(), Rights::PublicDomain);
    assert_eq!(words(&s.song, "Verse 1"), "Rain is coming|Hear it fall");
    assert_eq!(words(&s.song, "Verse 3"), "Boots are wet");
    // The order leaves the second "Verse 2" out, so it cannot be trusted.
    assert_eq!(
        s.notes,
        [
            Note::VerseNumberTwice {
                number: 2,
                renamed: 3
            },
            Note::OrderIgnored
        ]
    );
    assert_eq!(order(&s.song).len(), 6);

    let body =
        "PlayOrder:Verse 1,Chorus,Verse 2\n\n[Verse 1]\nRain\n\n[Chorus]\nDrum\n\n[Verse 2]\nMud\n";
    let i = read(
        "1.txt",
        &labelled("Projection Permitted Under", body),
        &book(),
    );
    assert_eq!(order(&i.songs[0].song), ["Verse 1", "Chorus", "Verse 2"]);
    assert_eq!(i.songs[0].rights(), Rights::NeedsLicence);
    assert_eq!(i.songs[0].song.credits.copyright, None);

    let text = labelled("projection not permitted", "\n[Verse 1]\nRain");
    let i = read("1.txt", &text, &book());
    assert_eq!(i.skipped[0].reason, SkipReason::NotPermitted);
    let all = ReadOptions {
        include_not_permitted: true,
        ..book()
    };
    assert_eq!(
        read("1.txt", &text, &all).songs[0].rights(),
        Rights::NotPermitted
    );

    let i = read(
        "1.txt",
        &labelled("Ask the vicar", "\n[Verse 1]\nRain"),
        &book(),
    );
    assert_eq!(i.songs[0].rights(), Rights::Unknown);
    assert_eq!(
        i.songs[0].notes,
        [Note::UnknownRights("Ask the vicar".into())]
    );
}

#[test]
fn formats_are_known_by_content() {
    let of = |text: &str| recognise(&file("x", text));
    assert_eq!(of(&map_book()), Some(Format::HymnMapJson));
    assert_eq!(of("{\"hymns\": []}"), Some(Format::HymnListJson));
    assert_eq!(of("12 \u{2014} A\n\n1\nB"), Some(Format::NumberedHymn));
    assert_eq!(of(&labelled("", "\nA")), Some(Format::LabelledHymn));
    assert_eq!(of("<song/>"), Some(Format::OpenLyrics));
    assert_eq!(of("Some words"), Some(Format::PlainText));
    assert_eq!(of("PK\u{3}\u{4}"), Some(Format::Bundle));
    assert_eq!(
        of("[{\"id\": 1, \"verses\": []}]"),
        Some(Format::HymnArrayJson)
    );
    assert_eq!(of("[Verse 1]\nSome words"), Some(Format::PlainText));
    assert_eq!(of("[1, 2]"), None);
    assert_eq!(of("{\"songs\": []}"), None);
    assert_eq!(of("{\"hymns\": "), None);
}

#[test]
fn a_list_with_the_refrain_after_each_verse() {
    let refrain = json!({"type": "refrain", "lines": ["Ring out", "Ring on"]});
    let text = json!([{"index": "007", "number": 7, "title": "Bell Song", "lyrics": [
        {"type": "verse", "index": 1, "lines": ["Bells on the hill"]}, refrain,
        {"type": "heading", "lines": ["Second tune"]},
        {"type": "verse", "index": 2, "lines": ["Bells by the sea"]}, refrain,
    ]}]);
    let i = read("a.json", &text.to_string(), &book());
    let s = &i.songs[0];
    assert_eq!(number(s), "7");
    assert_eq!(order(&s.song), ["Verse 1", "Refrain", "Verse 2", "Refrain"]);
    assert_eq!(s.song.groups().len(), 3);
    assert_eq!(words(&s.song, "Refrain"), "Ring out/Ring on");
    assert!(s.removed.iter().any(|r| r.text == "Second tune"));
}

#[test]
fn a_list_with_verses_and_one_chorus() {
    let text = json!([
        {"id": 1, "title": "Oar Song", "author": "Ada Obi", "verses": [["Pull for the shore"], ["Rest on the sand"]],
         "chorus": ["Row", "Row on"], "addedChorus": []},
        {"id": 2, "title": "Net Song", "author": "", "verses": [["Cast it wide"], ["Draw it in"]],
         "chorus": [], "addedChorus": ["Full to the brim"]},
        {"id": 3, "title": "Sail Song", "author": "", "verses": [["Up with the sail"]],
         "chorus": ["Blow"], "addedChorus": ["Home at last"]},
    ]);
    let i = read("a.json", &text.to_string(), &book());
    assert_eq!(
        order(&i.songs[0].song),
        ["Verse 1", "Chorus", "Verse 2", "Chorus"]
    );
    assert_eq!(i.songs[0].song.credits.authors, ["Ada Obi"]);
    assert_eq!(
        order(&i.songs[1].song),
        ["Verse 1", "Chorus", "Verse 2", "Chorus"]
    );
    assert_eq!(order(&i.songs[2].song), ["Verse 1", "Chorus", "Tag"]);
}

#[test]
fn a_list_that_says_where_the_words_come_from() {
    let hymn = |n: u32, copyright: &str| {
        json!({"number": n, "title": "Lamp Song", "copyright": copyright, "publisher": "Lamp Hymns (Ibadan, 1899)",
            "lyrics": [{"type": "verse", "lines": ["Trim the lamp tonight"]}]})
    };
    let text = json!([hymn(1, "Public domain"), hymn(2, "Ask the printer")]);
    let i = read("a.json", &text.to_string(), &book());
    let c = &i.songs[0].song.credits;
    assert_eq!(c.rights, Rights::PublicDomain);
    assert_eq!(c.publisher.as_deref(), Some("Lamp Hymns (Ibadan, 1899)"));
    let other = &i.songs[1];
    assert_eq!(other.song.credits.rights, Rights::Unknown);
    assert_eq!(other.notes, [Note::UnknownRights("Ask the printer".into())]);
}

// --- OpenLyrics ---

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<song xmlns="http://openlyrics.info/namespace/2009/song" version="0.9">
 <properties>
  <titles><title>Paper Kite</title><title>Kite Song</title></titles>
  <authors><author type="words">Ada Obi</author><author type="music">Ada Obi</author></authors>
  <copyright>© 2020 Test House</copyright><ccliNo>123</ccliNo>
  <verseOrder>v1 c v2 C</verseOrder>
  <songbooks><songbook name="TH" entry="7"/></songbooks>
  <themes><theme>Wind</theme></themes>
 </properties>
 <lyrics>
  <verse name="v1"><lines>String in <chord name="G"/>hand<br/>run the &amp; hill</lines><lines>let it go</lines></verse>
  <verse name="c"><lines>Up,<comment>loud</comment> up<br/>
     over the town</lines></verse>
  <verse name="v2"><lines>Tail of blue</lines></verse>
 </lyrics>
</song>"#;

#[test]
fn open_lyrics() {
    let i = plain("k.xml", XML);
    let s = &i.songs[0].song;
    assert_eq!(
        (s.title.as_str(), &s.aliases[..]),
        ("Paper Kite", &["Kite Song".to_owned()][..])
    );
    assert_eq!(order(s), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
    assert_eq!(
        words(s, "Verse 1"),
        "String in hand/Run the & hill|Let it go"
    );
    assert_eq!(words(s, "Chorus"), "Up, up/Over the town");
    assert_eq!(s.credits.authors, ["Ada Obi"]);
    assert_eq!(s.credits.copyright.as_deref(), Some("2020 Test House"));
    assert_eq!(s.credits.ccli_number.as_deref(), Some("123"));
    assert_eq!(s.credits.hymn.as_ref().unwrap().label(), "TH 7");
    assert_eq!(s.topics, ["Wind"]);
    let gone: Vec<_> = i.songs[0].removed.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(gone, ["G", "loud"]);
    let i = plain("k.xml", &XML.replace("v1 c v2 C", "v1 z9"));
    assert_eq!(i.songs[0].notes, [Note::OrderIgnored]);
}

#[test]
fn hostile_xml() {
    let why = |t: &str| plain("k.xml", t).skipped.remove(0).reason;
    let entity = "<!DOCTYPE song [<!ENTITY a SYSTEM \"file:///etc/passwd\">]><song>&a;</song>";
    assert!(matches!(why(entity), SkipReason::Unreadable(_)));
    let laughs = "<!DOCTYPE s [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;\">]><song>&b;</song>";
    assert!(matches!(why(laughs), SkipReason::Unreadable(_)));
    assert!(matches!(
        why(&"<a>".repeat(300_000)),
        SkipReason::Unreadable(_)
    ));
    assert!(matches!(why("<song><lyrics>"), SkipReason::Unreadable(_)));
    assert_eq!(why("<html/>"), SkipReason::UnknownFormat);
    assert_eq!(why("<song/>"), SkipReason::NoWords);
    let big = format!("<song>{}</song>", " ".repeat(MAX_XML));
    assert_eq!(why(&big), SkipReason::TooLarge);
}

// --- archives ---

fn archive(files: &[(&str, &[u8])]) -> SourceFile {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (name, bytes) in files {
        z.start_file(*name, o).unwrap();
        z.write_all(bytes).unwrap();
    }
    SourceFile {
        name: "x.rhemasongs".into(),
        bytes: z.finish().unwrap().into_inner(),
    }
}

fn reason(f: SourceFile) -> SkipReason {
    let mut i = read_files(&sources(vec![f]), &ReadOptions::default()).unwrap();
    assert!(i.songs.is_empty() && i.assets.is_empty() && i.playlists.is_empty());
    i.skipped.remove(0).reason
}

fn document(songs: &[Song]) -> Vec<u8> {
    serde_json::to_vec(&Bundle::new(songs.to_vec(), vec![], vec![])).unwrap()
}

#[test]
fn hostile_archives() {
    let ok = document(&[]);
    for name in [
        "../evil",
        "/etc/x",
        "themes/../x",
        "themes\\x",
        "themes/a/b",
        "C:x",
        "themes/NUL.json",
        "themes/.x",
    ] {
        let f = archive(&[("songs.json", &ok), (name, b"x")]);
        assert!(matches!(reason(f), SkipReason::Unreadable(_)), "{name}");
    }
    assert_eq!(
        reason(archive(&[("a.txt", b"x")])),
        SkipReason::UnknownFormat
    );
    assert!(matches!(
        reason(archive(&[("songs.json", b"{}")])),
        SkipReason::Unreadable(_)
    ));
    let newer = String::from_utf8(ok.clone())
        .unwrap()
        .replace("\"version\":1", "\"version\":9");
    assert!(matches!(
        reason(archive(&[("songs.json", newer.as_bytes())])),
        SkipReason::Unreadable(_)
    ));

    // Cut and flipped at many places: a reason or a clean read, never a panic.
    let good = archive(&[
        (
            "songs.json",
            &document(&[plain("a.txt", "La\nli").songs[0].song.clone()]),
        ),
        ("themes/a.json", b"{}"),
    ]);
    for at in 0..good.bytes.len() {
        let mut cut = good.clone();
        cut.bytes.truncate(at);
        let mut flip = good.clone();
        flip.bytes[at] ^= 0x55;
        for f in [cut, flip] {
            let _ = read_files(&sources(vec![f]), &ReadOptions::default());
        }
    }
}

#[test]
fn a_zip_bomb_stops_at_the_limit() {
    let zeros = vec![0_u8; 129 * 1024 * 1024];
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("songs.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    z.write_all(&zeros).unwrap();
    let bytes = z.finish().unwrap().into_inner();
    assert!(bytes.len() < 1024 * 1024);
    assert_eq!(
        reason(SourceFile {
            name: "b".into(),
            bytes
        }),
        SkipReason::TooLarge
    );
}

#[test]
fn damaged_songs_in_an_archive_are_skipped() {
    let good = plain("a.txt", "La la\nli li").songs.remove(0).song;
    let mut bad = plain("b.txt", "Lo lo").songs.remove(0).song;
    bad.arrangements[0].items[0].group = crate::model::GroupId(999);
    let f = archive(&[("songs.json", &document(&[good.clone(), bad, good]))]);
    let i = read_files(&sources(vec![f]), &ReadOptions::default()).unwrap();
    assert_eq!((i.songs.len(), i.skipped.len()), (1, 2));
}

// --- anything at all ---

#[test]
fn random_files_never_panic() {
    let seeds = [
        map_book(),
        XML.to_owned(),
        labelled("Public Domain", "PlayOrder:Verse 1\n\n[Verse 1]\nA\n"),
        "001 \u{2013} A\n\n1\nB\n\nRefrain\nC\n".to_owned(),
    ];
    let mut n = 7_u64;
    let mut next = |max: usize| {
        n = n
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(n >> 33).unwrap() % max
    };
    for round in 0..3_000 {
        let mut bytes = seeds[round % seeds.len()].clone().into_bytes();
        for _ in 0..=next(6) {
            let at = next(bytes.len());
            match next(3) {
                0 => bytes[at] = u8::try_from(next(256)).unwrap(),
                1 => drop(bytes.remove(at)),
                _ => bytes.insert(at, b"\n<>{}[]\"1:,&"[next(12)]),
            }
        }
        let i = read_files(
            &sources(vec![SourceFile {
                name: "f".into(),
                bytes,
            }]),
            &book(),
        )
        .unwrap();
        i.songs.iter().for_each(|s| s.song.check().unwrap());
    }
}

#[test]
fn folders_and_limits() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("b.txt"), "B b").unwrap();
    std::fs::write(d.path().join("a.txt"), "A a").unwrap();
    std::fs::write(d.path().join(".hidden"), "x").unwrap();
    std::fs::create_dir(d.path().join("sub")).unwrap();
    let s = load_paths(&[d.path().to_path_buf(), d.path().join("gone.txt")]);
    let names: Vec<_> = s.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.txt"]);
    assert_eq!(s.skipped[0].source, "gone.txt");
    let i = read_files(&s, &ReadOptions::default()).unwrap();
    assert_eq!((i.songs.len(), i.skipped.len()), (2, 1));

    // Other programs keep their files deeper; everything else there is left alone.
    let deep = d.path().join("sub/Data");
    std::fs::create_dir(&deep).unwrap();
    for n in ["Songs.db", "SongWords.db", "River.pro6", "notes.txt"] {
        std::fs::write(deep.join(n), "x").unwrap();
    }
    let names = |p: PathBuf| -> Vec<String> {
        let mut n: Vec<_> = load_paths(&[p]).files.into_iter().map(|f| f.name).collect();
        n.sort();
        n
    };
    assert_eq!(
        names(d.path().to_path_buf()),
        ["River.pro6", "SongWords.db", "Songs.db", "a.txt", "b.txt"]
    );
    assert_eq!(names(deep.join("Songs.db")), ["SongWords.db", "Songs.db"]);

    // A song typed while the other program is still open is in the file beside its database.
    let open = d.path().join("open.db");
    let db = rusqlite::Connection::open(&open).unwrap();
    db.pragma_update(None, "journal_mode", "wal").unwrap();
    db.execute_batch("CREATE TABLE a (t TEXT); INSERT INTO a VALUES ('new');")
        .unwrap();
    let before = std::fs::read(&open).unwrap();
    let read = load_paths(std::slice::from_ref(&open));
    let copy = foreign::open_database(&read.files[0].bytes).unwrap();
    let t: String = copy.query_row("SELECT t FROM a", [], |r| r.get(0)).unwrap();
    assert_eq!(t, "new");
    assert_eq!(
        std::fs::read(&open).unwrap(),
        before,
        "their file is left as it was"
    );
    std::fs::write(d.path().join("open.db-wal"), "not changes").unwrap();
    assert_eq!(load_paths(std::slice::from_ref(&open)).files.len(), 1);
    drop(db);

    let big = "la\n".repeat(MAX_TEXT / 3 + 1);
    assert_eq!(plain("a.txt", &big).skipped[0].reason, SkipReason::TooLarge);
    let many: String = (0..200)
        .map(|i| format!("[Part {i}]\nword{i}\n\n"))
        .collect();
    assert!(
        plain("a.txt", &many)
            .songs
            .iter()
            .all(|s| s.song.check().is_ok())
    );

    let out = d.path().join("x.rhemasongs");
    write_file(&out, b"1").unwrap();
    write_file(&out, b"22").unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"22");
    assert!(write_file(&d.path().join("no/such/x"), b"1").is_err());
}
