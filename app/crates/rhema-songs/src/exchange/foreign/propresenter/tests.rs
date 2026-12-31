//! The samples are built here, with words written for these tests.

use std::io::{Cursor, Write};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use zip::write::SimpleFileOptions;

use super::super::super::{
    Format, Incoming, IncomingSong, Note, ReadOptions, SkipReason, SourceFile, Sources, read_files,
    recognise,
};
use super::is_seven;
use crate::model::Song;

fn file(name: &str, bytes: impl Into<Vec<u8>>) -> SourceFile {
    SourceFile {
        name: name.into(),
        bytes: bytes.into(),
    }
}

fn read(name: &str, bytes: impl Into<Vec<u8>>) -> Incoming {
    let sources = Sources {
        files: vec![file(name, bytes)],
        skipped: Vec::new(),
    };
    read_files(&sources, &ReadOptions::default()).unwrap()
}

fn one(name: &str, bytes: impl Into<Vec<u8>>) -> IncomingSong {
    let mut i = read(name, bytes);
    assert_eq!(i.skipped, []);
    assert_eq!(i.songs.len(), 1);
    i.songs.remove(0)
}

fn order(s: &Song) -> Vec<&str> {
    let a = s.arrangement(s.default_arrangement()).unwrap();
    let name = |g| s.group(g).unwrap().name.as_str();
    a.items.iter().map(|o| name(o.group)).collect()
}

/// "Verse 1: a/b|c" for every part: `/` between lines, `|` between slides.
fn parts(s: &Song) -> Vec<String> {
    s.groups()
        .iter()
        .map(|g| {
            let slides: Vec<_> = g.slides.iter().map(|s| s.lines.join("/")).collect();
            format!("{}: {}", g.name, slides.join("|"))
        })
        .collect()
}

/// Rich Text as ProPresenter for Windows writes it; letters outside ASCII as `\u`.
fn rich(words: &str) -> String {
    let mut body = String::new();
    for c in words.chars() {
        match c {
            '\n' => body.push_str("\\par}\r\n{\\ltrch "),
            c if c.is_ascii() => body.push(c),
            c => body.push_str(&format!("\\u{}?", u32::from(c))),
        }
    }
    format!(
        "{{\\rtf1\\prortf1\\ansi\\ansicpg1252\\uc1\\deff2{{\\fonttbl{{\\f0\\fcharset0 Georgia;}}}}\
         {{\\colortbl;\\red0\\green0\\blue0;}}\\loch\\pard\\plain{{\\lang1033\\fs120\\cf1 {{\\ltrch \
         {body}\\li0\\qc\\par}}\r\n}}\r\n}}"
    )
}

fn packed(words: &str) -> String {
    BASE64_STANDARD.encode(rich(words))
}

const RIVER: &str = "The river runs home\nbeside the old road";
const LANTERN: &str = "Lift up the lantern\nover the harbour";
const YORUBA: &str = "\u{1ecd}\u{301} \u{1eb9} n\u{ed} odo";

// --- versions 4 to 6 ---

fn slide_45(label: &str, boxes: &[&str]) -> String {
    let boxes: String = boxes
        .iter()
        .map(|b| {
            format!(
                "<RVTextElement displayName=\"\" RTFData=\"{}\" serialization-array-index=\"0\">\
                 <_-RVRect3D-_position x=\"10\" y=\"10\" /></RVTextElement>",
                packed(b)
            )
        })
        .collect();
    format!(
        "<RVDisplaySlide enabled=\"1\" label=\"{label}\" UUID=\"S\"><cues \
         containerClass=\"NSMutableArray\" /><displayElements containerClass=\"NSMutableArray\">\
         <RVImageElement source=\"file://x.png\" />{boxes}</displayElements></RVDisplaySlide>\n"
    )
}

fn four(attributes: &str, slides: &[(&str, &[&str])]) -> String {
    let slides: String = slides.iter().map(|(l, b)| slide_45(l, b)).collect();
    format!(
        "<?xml version=\"1.0\"?>\n<RVPresentationDocument versionNumber=\"401\" {attributes}>\
         <slides containerClass=\"NSMutableArray\">{slides}</slides></RVPresentationDocument>"
    )
}

#[test]
fn version_4() {
    let xml = four(
        "artist=\"Harbour Choir\" author=\"Ada Obi, Femi Cole/J. Musa &amp; Tobi Ade and Ngozi Eze\" \
         CCLISongTitle=\"River Song\" CCLICopyrightInfo=\"2011 Harbour Music\" \
         CCLILicenseNumber=\"1234567\" CCLIArtistCredits=\"\"",
        &[
            ("Verse 1", &[RIVER]),
            ("", &["and on to the sea"]),
            ("Chorus", &[LANTERN]),
            ("Verse 2", &[YORUBA]),
            ("Chorus", &[LANTERN]),
            ("", &[]),
        ],
    );
    assert_eq!(
        recognise(&file("a.pro4", xml.as_str())),
        Some(Format::ProPresenter)
    );
    let s = one("a.pro4", xml).song;
    assert_eq!(s.title, "River Song");
    let c = &s.credits;
    assert_eq!(
        c.authors,
        ["Ada Obi", "Femi Cole", "J. Musa", "Tobi Ade", "Ngozi Eze"]
    );
    assert_eq!(c.singer.as_deref(), Some("Harbour Choir"));
    assert_eq!(c.copyright.as_deref(), Some("2011 Harbour Music"));
    assert_eq!(c.ccli_number.as_deref(), Some("1234567"));
    assert_eq!(
        parts(&s),
        [
            "Verse 1: The river runs home/Beside the old road|And on to the sea",
            "Chorus: Lift up the lantern/Over the harbour",
            "Verse 2: \u{1ecc}\u{301} \u{1eb9} n\u{ed} odo",
        ]
    );
    assert_eq!(order(&s), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
}

#[test]
fn version_5() {
    let group = |name: &str, id: &str, slides: &str| {
        format!(
            "<RVSlideGrouping name=\"{name}\" uuid=\"{id}\" color=\"0 0 0 0\"><slides \
             containerClass=\"NSMutableArray\">{slides}</slides></RVSlideGrouping>"
        )
    };
    // The same words in a second box are one; other words are kept.
    let verse = slide_45("", &[RIVER, RIVER, "", "and on to the sea"]);
    let xml = format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?><!-- x -->\
         <RVPresentationDocument versionNumber=\"500\" artist=\"\" author=\"Ada Obi\" \
         CCLIArtistCredits=\"Harbour Choir\" CCLISongTitle=\"\" selectedArrangementID=\"{{aa-1}}\">\
         <groups containerClass=\"NSMutableArray\">{}{}</groups>\
         <arrangements containerClass=\"NSMutableArray\"><RVSongArrangement name=\"Short\" \
         uuid=\"AA-1\"><groupIDs containerClass=\"NSMutableArray\">\
         <NSMutableString serialization-native-value=\"G-2\" />\
         <NSMutableString serialization-native-value=\"g-1\" /></groupIDs></RVSongArrangement>\
         </arrangements></RVPresentationDocument>",
        group("Verse 1", "G-1", &verse),
        group("Chorus", "G-2", &slide_45("ignored", &[LANTERN])),
    );
    let s = one("River_Song.pro5", xml).song;
    assert_eq!(s.title, "River Song", "the file name");
    assert_eq!(s.credits.authors, ["Ada Obi"]);
    assert_eq!(s.credits.singer.as_deref(), Some("Harbour Choir"));
    let all = parts(&s).join(" ");
    assert_eq!(all.matches("The river runs home").count(), 1);
    assert!(all.contains("nd on to the sea"), "{all}");
    assert_eq!(order(&s), ["Chorus", "Verse 1"]);
}

fn six(attributes: &str, order: &[&str]) -> String {
    let slide = |text: &str| {
        format!(
            "<RVDisplaySlide enabled=\"true\" label=\"\">\n<array rvXMLIvarName=\"cues\" />\n\
             <array rvXMLIvarName=\"displayElements\">\n<RVTextElement displayName=\"\">\n\
             <RVRect3D rvXMLIvarName=\"position\">{{10 10 0 1004 748}}</RVRect3D>\n{text}\n\
             </RVTextElement>\n</array>\n</RVDisplaySlide>"
        )
    };
    let string =
        |name: &str, v: String| format!("<NSString rvXMLIvarName=\"{name}\">{v}</NSString>");
    let rtf = |w: &str| {
        let plain = string("PlainText", BASE64_STANDARD.encode("not this one"));
        slide(&(plain + &string("RTFData", packed(w))))
    };
    let plain = slide(&string("PlainText", BASE64_STANDARD.encode(LANTERN)));
    let group = |name: &str, id: &str, slides: &str| {
        format!(
            "<RVSlideGrouping name=\"{name}\" uuid=\"{id}\"><array rvXMLIvarName=\"slides\">\
             {slides}</array></RVSlideGrouping>"
        )
    };
    let ids: String = order
        .iter()
        .map(|id| format!("<NSString>{id}</NSString>"))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<RVPresentationDocument versionNumber=\"600\" \
         selectedArrangementID=\"A-2\" {attributes}>\n<RVTimeline rvXMLIvarName=\"timeline\" />\n\
         <array rvXMLIvarName=\"groups\">{}{}{}</array>\n<array rvXMLIvarName=\"arrangements\">\
         <RVSongArrangement name=\"Other\" uuid=\"A-1\"><array rvXMLIvarName=\"groupIDs\" />\
         </RVSongArrangement><RVSongArrangement name=\"Sunday\" uuid=\"A-2\">\
         <array rvXMLIvarName=\"groupIDs\">{ids}</array></RVSongArrangement></array>\n\
         </RVPresentationDocument>",
        group("Verse 1", "G-1", &(rtf(RIVER) + &rtf("and on to the sea"))),
        group("Chorus", "G-2", &plain),
        group("Verse 2", "G-3", &rtf(YORUBA)),
    )
}

const CREDITS_6: &str = "CCLIAuthor=\"Ada Obi, Femi Cole\" CCLIArtistCredits=\"Harbour Choir\" \
     CCLISongTitle=\"River Song\" CCLIPublisher=\"Harbour Music\" CCLICopyrightYear=\"2019\" \
     CCLISongNumber=\"7654321\"";

#[test]
fn version_6() {
    let s = one("a.pro6", six(CREDITS_6, &["G-1", "G-2", "G-3", "G-2"])).song;
    let c = &s.credits;
    assert_eq!(s.title, "River Song");
    assert_eq!(c.authors, ["Ada Obi", "Femi Cole"]);
    assert_eq!(c.singer.as_deref(), Some("Harbour Choir"));
    assert_eq!(c.copyright.as_deref(), Some("2019 Harbour Music"));
    assert_eq!(c.publisher.as_deref(), Some("Harbour Music"));
    assert_eq!(c.ccli_number.as_deref(), Some("7654321"));
    assert_eq!(order(&s), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
    assert_eq!(
        parts(&s)[1],
        "Chorus: Lift up the lantern/Over the harbour",
        "plain text when there is no Rich Text"
    );
    // An arrangement with a group that is gone is not followed.
    let i = one("a.pro6", six("", &["G-2", "G-9"]));
    assert_eq!(i.song.title, "a");
    assert_eq!(i.notes, [Note::OrderIgnored]);
    assert_eq!(order(&i.song), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
    // One that sings every part once is.
    let s = one("a.pro6", six("", &["G-1", "G-2", "G-3"])).song;
    assert_eq!(order(&s), ["Verse 1", "Chorus", "Verse 2"]);
}

#[test]
fn bad_xml_is_a_reason() {
    let empty = four("CCLISongTitle=\"Blank\"", &[("Verse 1", &[""])]);
    let i = read("a.pro4", empty);
    assert_eq!(i.skipped[0].reason, SkipReason::NoWords);
    assert_eq!(i.skipped[0].title.as_deref(), Some("Blank"));

    let deep = format!("<RVPresentationDocument>{}", "<slides>".repeat(50_000));
    let entity = "<!DOCTYPE a [<!ENTITY b \"c\">]><RVPresentationDocument artist=\"&b;\"/>";
    let many = format!(
        "<RVPresentationDocument>{}</RVPresentationDocument>",
        "<a/>".repeat(400_000)
    );
    for bad in [deep.as_str(), entity, &many] {
        let i = read("a.pro6", bad);
        assert!(i.songs.is_empty());
        assert_eq!(i.skipped.len(), 1);
    }
    // Every slide a "Verse 1" of its own.
    let words: Vec<String> = (0..900).map(|n| format!("Boat {n} on the bay")).collect();
    let boxes: Vec<[&str; 1]> = words.iter().map(|w| [w.as_str()]).collect();
    let slides: Vec<(&str, &[&str])> = boxes
        .iter()
        .enumerate()
        .map(|(i, b)| (if i % 2 == 0 { "Verse 1" } else { "Verse 2" }, &b[..]))
        .collect();
    let i = read("a.pro4", four("", &slides));
    assert!(matches!(i.skipped[0].reason, SkipReason::OverLimit(_)));

    let whole = six(CREDITS_6, &["G-1"]);
    for n in (0..whole.len()).step_by(7) {
        read("a.pro6", &whole.as_bytes()[..n]);
    }
}

// --- version 7 ---

fn varint(mut n: u64, out: &mut Vec<u8>) {
    while n > 0x7f {
        out.push((n & 0x7f) as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// A field holding text, bytes or a message.
fn f(number: u64, bytes: impl AsRef<[u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    varint(number << 3 | 2, &mut out);
    varint(bytes.as_ref().len() as u64, &mut out);
    out.extend_from_slice(bytes.as_ref());
    out
}

fn number(field: u64, n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    varint(field << 3, &mut out);
    varint(n, &mut out);
    out
}

fn uuid(field: u64, id: &str) -> Vec<u8> {
    f(field, f(1, id))
}

fn cue(id: &str, boxes: &[&str]) -> Vec<u8> {
    let elements: Vec<u8> = boxes
        .iter()
        .flat_map(|b| {
            let text = [f(3, f(1, "font")), f(5, rich(b))].concat();
            let graphic = [uuid(1, "E-1"), f(2, "Lyrics"), f(13, text)].concat();
            f(1, [f(1, graphic), number(4, 3)].concat())
        })
        .collect();
    let shown = [f(1, elements), f(2, f(1, rich("a note, not words")))].concat();
    let action = [uuid(1, "X-1"), number(9, 11), f(23, f(2, shown))].concat();
    let media = [uuid(1, "X-2"), number(9, 2), f(20, "clip")].concat();
    f(
        13,
        [uuid(1, id), f(10, media), f(10, action), number(12, 1)].concat(),
    )
}

fn cue_group(id: &str, name: &str, cues: &[&str]) -> Vec<u8> {
    let group = [uuid(1, id), f(2, name)].concat();
    let cues: Vec<u8> = cues.iter().flat_map(|c| uuid(2, c)).collect();
    f(12, [f(1, group), cues].concat())
}

fn arrangement(id: &str, groups: &[&str]) -> Vec<u8> {
    let groups: Vec<u8> = groups.iter().flat_map(|g| uuid(3, g)).collect();
    f(11, [uuid(1, id), f(2, "Sunday"), groups].concat())
}

fn seven() -> Vec<u8> {
    let ccli = [
        f(1, "Ada Obi & Femi Cole"),
        f(2, "Harbour Choir"),
        f(3, "River Song"),
        f(4, "Harbour Music"),
        number(5, 2019),
        number(6, 7_654_321),
        number(7, 1),
    ];
    // A duration, eight bytes wide.
    let mut wide = Vec::new();
    varint(20 << 3 | 1, &mut wide);
    wide.extend_from_slice(&1.5_f64.to_le_bytes());
    [
        f(1, number(1, 2)),
        uuid(2, "P-1"),
        f(3, "River Song 2"),
        uuid(10, "a-2"),
        arrangement("A-1", &["G-1"]),
        arrangement("A-2", &["G-2", "G-1", "g-2", "G-3"]),
        cue_group("G-1", "Verse 1", &["C-1", "C-2", "C-gone"]),
        cue_group("G-2", "Chorus", &["C-3"]),
        cue_group("G-3", "Verse 2", &["C-4"]),
        // Kept in another order than sung.
        cue("C-4", &[YORUBA]),
        cue("C-3", &[LANTERN, LANTERN]),
        cue("C-2", &["and on to the sea"]),
        cue("C-1", &[RIVER]),
        f(14, ccli.concat()),
        number(19, 0),
        wide,
        f(40, "from a later version"),
    ]
    .concat()
}

#[test]
fn version_7() {
    let bytes = seven();
    assert_eq!(
        recognise(&file("a.pro", bytes.clone())),
        Some(Format::ProPresenter)
    );
    let s = one("a.pro", bytes).song;
    let c = &s.credits;
    assert_eq!(s.title, "River Song");
    assert_eq!(c.authors, ["Ada Obi", "Femi Cole"]);
    assert_eq!(c.singer.as_deref(), Some("Harbour Choir"));
    assert_eq!(c.copyright.as_deref(), Some("2019 Harbour Music"));
    assert_eq!(c.publisher.as_deref(), Some("Harbour Music"));
    assert_eq!(c.ccli_number.as_deref(), Some("7654321"));
    assert_eq!(
        parts(&s),
        [
            "Verse 1: The river runs home/Beside the old road|And on to the sea",
            "Chorus: Lift up the lantern/Over the harbour",
            "Verse 2: \u{1ecc}\u{301} \u{1eb9} n\u{ed} odo",
        ]
    );
    assert_eq!(order(&s), ["Chorus", "Verse 1", "Chorus", "Verse 2"]);

    let bare = [
        f(3, "Lantern"),
        cue_group("G-1", "", &["C-1"]),
        cue("C-1", &[LANTERN]),
    ];
    let s = one("a.pro", bare.concat()).song;
    assert_eq!(s.title, "Lantern");
    assert_eq!(s.credits.copyright, None);
    let silent = [cue_group("G-1", "", &["C-1"]), cue("C-1", &[])];
    let i = read("Quiet.pro", silent.concat());
    assert_eq!(i.skipped[0].reason, SkipReason::NoWords);
    assert_eq!(i.skipped[0].title.as_deref(), Some("Quiet"));
}

/// Numbers that are the same on every run.
fn random(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 16) as usize
}

#[test]
fn broken_version_7_never_panics() {
    let whole = seven();
    let mut out = Incoming::default();
    let mut try_it = |b: &[u8]| {
        read("a.pro", b);
        // Also past the check that would have refused it.
        let _ = super::read_seven(b, "a.pro", &ReadOptions::default(), &mut out);
    };
    for n in 0..whole.len() {
        try_it(&whole[..n]);
    }
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    for _ in 0..600 {
        let mut b = whole.clone();
        for _ in 0..=random(&mut seed) % 4 {
            let at = random(&mut seed) % b.len();
            b[at] = random(&mut seed) as u8;
        }
        try_it(&b);
    }
    // Lengths and numbers that do not fit.
    let long = [0xff; 12];
    try_it(&long);
    try_it(&[&[0x6a][..], &long[..9], &[1]].concat());
}

#[test]
fn other_files_are_not_version_7() {
    let mut seed = 42;
    for n in 0..3_000 {
        let b: Vec<u8> = (0..n % 300).map(|_| random(&mut seed) as u8).collect();
        assert!(!is_seven(&b));
    }
    assert!(!is_seven(b""));
    assert!(!is_seven(b"jjbbjjbb Lift up the lantern"));
    assert!(!is_seven(&f(3, "only a name")));
    assert!(!is_seven(&cue("C-1", &[RIVER])));
    // A group without an id, and a field with the wrong type.
    let whole = seven();
    assert!(is_seven(&whole));
    assert!(!is_seven(&[whole.clone(), f(12, f(1, ""))].concat()));
    assert!(!is_seven(&[whole.clone(), number(14, 1)].concat()));
    assert!(!is_seven(&[whole, vec![0]].concat()));
}

#[test]
fn one_long_cue_used_everywhere_is_too_large() {
    let words = "Row on ".repeat(20_000);
    let cues = vec!["C-1"; 5_000];
    let b = [cue_group("G-1", "Verse 1", &cues), cue("C-1", &[&words])];
    let i = read("a.pro", b.concat());
    assert_eq!(i.skipped[0].reason, SkipReason::TooLarge);
}

// --- zips ---

fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// The end of a zip as ProPresenter 7 is known to write it: zip64 records, and a list of files said
/// to be 98 bytes longer than it is.
fn odd_ending(zip: &[u8]) -> Vec<u8> {
    let end = zip.len() - 22;
    let word = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap());
    let count = u16::from_le_bytes(zip[end + 10..end + 12].try_into().unwrap());
    let mut out = zip[..end].to_vec();
    out.extend(b"PK\x06\x06");
    out.extend(44_u64.to_le_bytes());
    out.extend([45, 0, 45, 0]);
    out.extend([0; 8]);
    out.extend(u64::from(count).to_le_bytes());
    out.extend(u64::from(count).to_le_bytes());
    out.extend((u64::from(word(end + 12)) + 98).to_le_bytes());
    out.extend(u64::from(word(end + 16)).to_le_bytes());
    out.extend(b"PK\x06\x07\0\0\0\0");
    out.extend((end as u64).to_le_bytes());
    out.extend(1_u32.to_le_bytes());
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([0xff; 12]);
    out.extend([0, 0]);
    out
}

#[test]
fn zips_of_every_version() {
    let four = four("CCLISongTitle=\"Four\"", &[("Verse 1", &[RIVER])]);
    let six = six("CCLISongTitle=\"Six\"", &["G-1"]);
    let seven = seven();
    let z = zipped(&[
        ("data", b"\x01\x02"),
        ("Media/clip.mp4", b"\0\0\0\0"),
        ("../../d.pro", &seven),
        ("a/b.PRO4", four.as_bytes()),
        ("a/broken.pro6", b"<RVPresentationDocument"),
        ("a/c.pro6", six.as_bytes()),
        ("__MACOSX/a/._c.pro6", b"\0\x05\x16\x07"),
    ]);
    for bytes in [z.clone(), odd_ending(&z)] {
        assert_eq!(
            recognise(&file("Sunday.probundle", bytes.clone())),
            Some(Format::ProPresenter)
        );
        let i = read("Sunday.probundle", bytes);
        let titles: Vec<_> = i.songs.iter().map(|s| s.song.title.as_str()).collect();
        assert_eq!(titles, ["River Song", "Four", "Six"]);
        let from: Vec<_> = i.songs.iter().map(|s| s.source.as_str()).collect();
        assert_eq!(from, ["d.pro", "b.PRO4", "c.pro6"]);
        assert_eq!(i.skipped.len(), 1);
        assert_eq!(i.skipped[0].source, "broken.pro6");
    }
    for n in (0..z.len()).step_by(5) {
        read("Sunday.probundle", &z[..n]);
    }
    let huge = vec![b' '; super::MAX_DOCUMENT + 1];
    let i = read("a.pro6x", zipped(&[("a.pro6", &huge), ("b.pro", &seven)]));
    assert_eq!(i.skipped[0].reason, SkipReason::TooLarge);
    assert_eq!(i.songs.len(), 1);
}

/// Real files, kept outside the repository. Prints no words.
/// `RHEMA_SONG_SAMPLES=…/songs cargo test -p rhema-songs real_files -- --ignored --nocapture`
#[test]
#[ignore = "needs RHEMA_SONG_SAMPLES"]
fn real_files_agree() {
    let folder = std::env::var("RHEMA_SONG_SAMPLES").unwrap();
    let folder = std::path::Path::new(&folder).join("propresenter");
    let mut first: Option<Song> = None;
    let mut read = 0;
    for e in std::fs::read_dir(folder).unwrap() {
        let path = e.unwrap().path();
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        if !["pro4", "pro5", "pro6"].contains(&&*ext) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let slides = String::from_utf8_lossy(&bytes)
            .matches("<RVTextElement ")
            .count();
        let i = one(&path.file_name().unwrap().to_string_lossy(), bytes);
        let s = i.song;
        let lines = |g: &crate::model::Group| g.slides.iter().map(|s| s.lines.len()).sum();
        let counts: Vec<usize> = s.groups().iter().map(lines).collect();
        println!("{ext}: {:?}, {slides} text boxes", s.title);
        println!("  order {:?}, lines {counts:?}", order(&s));
        println!("  {:?}", s.credits);
        println!("  notes {:?}, removed {}", i.notes, i.removed.len());
        assert!(i.removed.is_empty() && i.notes.is_empty());
        assert!(counts.iter().sum::<usize>() >= slides, "a line was lost");
        if let Some(f) = &first {
            assert_eq!(f.title, s.title);
            assert_eq!(f.credits, s.credits);
            assert_eq!(order(f), order(&s));
            assert!(parts(f) == parts(&s), "the words differ");
        }
        first.get_or_insert(s);
        read += 1;
    }
    assert_eq!(read, 3);
}
