use std::collections::HashMap;

use super::*;
use crate::fold::fold;

fn read(text: &str) -> Parsed {
    parse(text, &ParseOptions::default())
}

fn names(p: &Parsed) -> Vec<&str> {
    p.groups.iter().map(|g| g.name.as_str()).collect()
}

fn sung(p: &Parsed) -> Vec<&str> {
    p.order.iter().map(|&i| p.groups[i].name.as_str()).collect()
}

fn slides(p: &Parsed, group: usize) -> Vec<Vec<&str>> {
    p.groups[group]
        .slides
        .iter()
        .map(|s| s.lines.iter().map(String::as_str).collect())
        .collect()
}

fn removed(p: &Parsed) -> Vec<(&str, Why)> {
    p.removed.iter().map(|r| (r.text.as_str(), r.why)).collect()
}

#[test]
fn bracketed_song_with_repeats() {
    let p = read(
        "[Verse 1]\nlantern on the river\nshining for the lost\n\n[Chorus]\nCarry me over\nCarry me home\n\n\
         [Verse 2]\nNight is nearly ended\n\n[Chorus]\nCarry me over\ncarry me home!\n\n[Bridge]\nHigher\n\n[Chorus]",
    );
    assert_eq!(names(&p), ["Verse 1", "Chorus", "Verse 2", "Bridge"]);
    assert_eq!(
        sung(&p),
        ["Verse 1", "Chorus", "Verse 2", "Chorus", "Bridge", "Chorus"]
    );
    assert_eq!(
        slides(&p, 0),
        [["Lantern on the river", "Shining for the lost"]]
    );
}

#[test]
fn text_before_a_heading_is_lyrics() {
    let p = read("Quiet waters\n\nVerse 1:\nLead me");
    assert_eq!(names(&p), ["Lyrics", "Verse 1"]);
    assert_eq!(names(&read("Quiet waters\nLead me")), ["Lyrics"]);
}

#[test]
fn label_prefix_and_call_and_response() {
    let p =
        read("Leader: Who is worthy\nAll: You are worthy\nLeader: Who is holy\nAll: You are holy");
    assert_eq!(names(&p), ["Leader", "All", "Leader 2", "All 2"]);
    assert_eq!(slides(&p, 1), [["You are worthy"]]);
}

#[test]
fn numbered_hymn_sings_the_refrain_after_every_verse() {
    for text in [
        "1. Hills of early light\nWake and sing\n\nRef.\nGlory in the morning\n\n2. Fields of golden rain\n\n3. Seas of quiet deep",
        "1\nHills of early light\nWake and sing\n\nRefrain\nGlory in the morning\n\n2\nFields of golden rain\n\n3\nSeas of quiet deep",
        "1 Hills of early light\nWake and sing\nR:\nGlory in the morning\n2 Fields of golden rain\n3 Seas of quiet deep",
        "1) Hills of early light\nWake and sing\n(Chorus)\nGlory in the morning\n2) Fields of golden rain\n3) Seas of quiet deep",
    ] {
        let p = read(text);
        let r = p.groups[1].name.as_str();
        assert_eq!(names(&p), ["Verse 1", r, "Verse 2", "Verse 3"], "{text}");
        assert_eq!(sung(&p), ["Verse 1", r, "Verse 2", r, "Verse 3", r]);
        // The source keeps the refrain once.
        assert_eq!(p.source_text().matches(&format!("[{r}]")).count(), 1);
    }
}

#[test]
fn refrain_rule_needs_a_hymn() {
    let p =
        read("[Verse 1]\nA new day\n[Chorus]\nSing out\n[Verse 2]\nA new night\n[Bridge]\nRise");
    assert_eq!(sung(&p), ["Verse 1", "Chorus", "Verse 2", "Bridge"]);
    let p = read("[Verse 1]\nA new day\n[Verse 2]\nA new night\n[Chorus]\nSing out");
    assert_eq!(sung(&p), ["Verse 1", "Verse 2", "Chorus"]);
}

#[test]
fn numbers_that_do_not_run_in_order_stay_lyrics() {
    let p = read("10,000 mornings rise\nAnd 3 more\n3 days later He came\n1 voice");
    assert_eq!(names(&p), ["Lyrics"]);
    assert_eq!(p.removed, []);
    assert_eq!(p.slide_count(), 2);
    // A stricter numbering wins over a sung number.
    let p = read("1. Hills\n2. Fields\n3 days later He came");
    assert_eq!(names(&p), ["Verse 1", "Verse 2"]);
    assert_eq!(slides(&p, 1), [["Fields", "3 days later He came"]]);
    // 1, 3 does not run.
    assert_eq!(names(&read("1. Hills\n3. Fields")), ["Lyrics"]);
}

#[test]
fn slides_split_by_lines_and_blank_lines() {
    let five = "a one\nb two\nc three\nd four\ne five";
    assert_eq!(
        slides(&read(five), 0),
        [
            vec!["A one", "B two"],
            vec!["C three", "D four"],
            vec!["E five"]
        ]
    );
    for (n, want) in [(0, 5), (1, 5), (2, 3), (3, 2), (4, 2), (9, 2)] {
        assert_eq!(
            parse(five, &ParseOptions::lines(n)).slide_count(),
            want,
            "{n}"
        );
    }
    assert_eq!(read("a one\n\nb two\nc three").slide_count(), 2);
}

#[test]
fn captions_belong_to_their_slide() {
    let p = read(
        "One line\nTwo line\n> after two\nThree line\n\n> before four\nFour line\n\n> after all",
    );
    let caps: Vec<Option<&str>> = p.groups[0]
        .slides
        .iter()
        .map(|s| s.caption.as_deref())
        .collect();
    assert_eq!(
        caps,
        [Some("after two"), None, Some("before four\nafter all")]
    );
    let only = read("> alone");
    assert_eq!(only.groups[0].slides.len(), 1);
    assert!(!only.is_empty());
}

#[test]
fn web_paste_is_cleaned_and_listed() {
    let p = read(
        "12 ContributorsLantern Song Lyrics\nKey: G\n[Verse 1]\nG  D/F#  Em  C\nLantern on the river (x2)\n[Repeat]\n\
         You might also likeShining for the lost\nhttps://example.org/lantern\n42\nWe sing it on repeat\nHome at last15Embed",
    );
    assert_eq!(p.title.as_deref(), Some("Lantern Song"));
    assert_eq!(
        slides(&p, 0),
        [
            ["Lantern on the river", "Shining for the lost"],
            ["We sing it on repeat", "Home at last"]
        ]
    );
    assert_eq!(
        removed(&p),
        [
            ("12 ContributorsLantern Song Lyrics", Why::TitleLine),
            ("Key: G", Why::Metadata),
            ("G D/F# Em C", Why::Chords),
            ("(x2)", Why::RepeatMark),
            ("[Repeat]", Why::RepeatMark),
            ("You might also like", Why::WebClutter),
            ("https://example.org/lantern", Why::WebClutter),
            ("42", Why::NumberOnly),
            ("15Embed", Why::WebClutter),
        ]
    );
    assert_eq!(p.cleaned_up(), 9);
}

#[test]
fn credits_are_kept_and_listed() {
    let p = read(
        "Verse 1\nLantern on the river\n\nCCLI Song # 7654321\nAda Obi | Femi Cole\n© 2019 Hillside Songs\nCCLI License # 11",
    );
    assert_eq!(p.credits.ccli_number.as_deref(), Some("7654321"));
    assert_eq!(p.credits.authors, ["Ada Obi", "Femi Cole"]);
    assert_eq!(p.credits.copyright.as_deref(), Some("2019 Hillside Songs"));
    assert_eq!(p.removed.len(), 4);
    assert!(p.removed.iter().all(|r| r.why == Why::Credit));
    assert_eq!(p.slide_count(), 1);
}

#[test]
fn spacing_and_capitals() {
    let p = read("\u{feff}  'twas\tdark\u{a0}\u{a0}and\u{200b}cold  \r\nọ̀rẹ́ mi\rßig\n3 birds");
    assert_eq!(
        slides(&p, 0),
        [["'Twas dark and cold", "Ọ̀rẹ́ mi"], ["ßig", "3 birds"]]
    );
}

#[test]
fn yoruba_hausa_and_igbo_keep_their_marks() {
    let text =
        "1. Ẹ yin Olúwa l’ókè\nẸ jọ́sìn fún un\n\nÈgbè:\n\n2. Ƙaunarka ta ɗauke ni\nỌ dị mma, ọṅụ m";
    let p = read(text);
    assert_eq!(slides(&p, 0)[0], ["Ẹ yin Olúwa l’ókè", "Ẹ jọ́sìn fún un"]);
    assert_eq!(
        slides(&p, 1)[0],
        ["Ƙaunarka ta ɗauke ni", "Ọ dị mma, ọṅụ m"]
    );
    // An unknown heading stays and is marked (SONG-27).
    assert_eq!(
        p.hints,
        [HeadingHint {
            line: 4,
            text: "Ègbè:".into()
        }]
    );
}

#[test]
fn make_it_a_group() {
    let text = "[Men only]\nWe will stand";
    assert_eq!(read(text).hints.len(), 1);
    let o = ParseOptions {
        extra_headings: vec!["Men only".into()],
        ..Default::default()
    };
    let p = parse(text, &o);
    assert_eq!((names(&p), p.hints.len()), (vec!["Men only"], 0));
    assert_eq!(p.groups[0].kind, GroupKind::Custom);
}

#[test]
fn display_groups_keep_a_card() {
    let p = read("[Intro]\n\n[Verse 1]\nMorning\n\n[Chorus]");
    assert_eq!(p.groups[0].slides.len(), 1);
    assert!(p.groups[0].kind.is_display());
    assert_eq!(p.groups[2].slides.len(), 0);
}

#[test]
fn plain_verse_headings_are_numbered() {
    let p = read("Verse\nMorning\n\nVerse\nEvening\n\nVerse 2\nMidnight");
    assert_eq!(names(&p), ["Verse 1", "Verse 3", "Verse 2"]);
    let p = read("Verse 1\nMorning\n\nVerse 1\nEvening");
    assert_eq!(names(&p), ["Verse 1", "Verse 1b"]);
}

#[test]
fn rename_checks_names() {
    let mut p = read("[Verse 1]\nMorning\n[Chorus]\nSing");
    assert_eq!(p.rename_group(0, " chorus "), Err(RenameError::NameTaken));
    assert_eq!(p.rename_group(0, "a]b"), Err(RenameError::BadName));
    assert_eq!(p.rename_group(9, "Tag"), Err(RenameError::NoSuchGroup));
    p.rename_group(0, "Tag").unwrap();
    assert_eq!(p.groups[0].kind, GroupKind::Tag);
}

#[test]
fn online_words_get_guessed_names() {
    let p = name_parts(
        "Dawn is near\nWake up\n\nSing it out\nLoud and clear\n\nNoon is here\n\nSing it out,\nloud and clear\n\nNight will fall",
        &ParseOptions::default(),
    );
    assert!(p.guessed_names);
    assert_eq!(names(&p), ["Verse 1", "Chorus", "Verse 2", "Verse 3"]);
    assert_eq!(
        sung(&p),
        ["Verse 1", "Chorus", "Verse 2", "Chorus", "Verse 3"]
    );
    // Real headings are used when there are any.
    let p = name_parts("[Bridge]\nDawn\n\nDusk", &ParseOptions::default());
    assert!(!p.guessed_names);
    assert_eq!(names(&p), ["Bridge"]);
    assert!(name_parts("", &ParseOptions::default()).groups.is_empty());
    assert_eq!(
        plain_from_synced("[00:01.20]Dawn is near\n[00:04.00] [00:09.10]Wake\n[Chorus]"),
        "Dawn is near\nWake\n[Chorus]"
    );
}

// --- property loops ---------------------------------------------------------------------------

/// xorshift: the same sequence on every run and machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.next(from.len())]
    }
}

#[rustfmt::skip]
const PIECES: &[&str] = &[
    "[Verse 1]", "[Chorus]", "Chorus:", "Chorus", "(Bridge)", "Ref.", "R:", "[Men only]", "[", "]", "(", ")", ">",
    "> ", "1.", "2.", "3.", "1", "2", "3 ", "10,000", "(x2)", "x3", "[Repeat]", "Repeat", "repeat Chorus", "G", "Em",
    "D/F#", "a", "Lyrics", "Embed", "15Embed", "©", "Copyright", "CCLI Song # 12", "CCLI", "Words by", "Ada Obi",
    " | ", "Album:", "Key:", "www.x.org", "Title:", "All:", "Leader:", "ọlọ́run", "Ẹ", "\u{301}", "\u{200b}", "\u{200d}",
    "\u{a0}", "\t", "ß", "ǆ", "'", "—", "…", "🙂", "wind", "river", "over", "home", "light", ".", ":", "you might also like",
    "-", "\u{0}", "\u{feff}", "public domain", "[Verse 2 - Choir]", "[Instrumental]", "Verse", "\u{2028}",
];

fn garbage(r: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..r.next(60) {
        s.push_str(r.pick(PIECES));
        s.push_str(r.pick(&["", " ", " ", "\n", "\n", "\n\n", "\r\n"]));
    }
    s
}

/// Letters and digits only, so that cutting "15Embed" off "home15Embed" loses nothing.
fn letters(text: &str, into: &mut HashMap<char, usize>) {
    for c in fold(text).chars().filter(|c| *c != ' ') {
        *into.entry(c).or_default() += 1;
    }
}

#[test]
fn no_word_is_ever_lost() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..4_000 {
        let text = garbage(&mut r);
        let p = read(&text);
        // Everything the operator can still see after a paste.
        let mut kept = HashMap::new();
        for &i in &p.printed {
            letters(&p.groups[i].name, &mut kept);
            for s in &p.groups[i].slides {
                s.lines.iter().for_each(|l| letters(l, &mut kept));
                letters(s.caption.as_deref().unwrap_or_default(), &mut kept);
            }
        }
        p.removed.iter().for_each(|r| letters(&r.text, &mut kept));
        let mut want = HashMap::new();
        letters(&text, &mut want);
        for (c, n) in want {
            let got = kept.get(&c).copied().unwrap_or(0);
            assert!(
                got >= n,
                "round {round}: {c:?} {got} < {n}\n{text:?}\n{p:#?}"
            );
        }
    }
}

#[test]
fn every_sung_line_keeps_its_place() {
    // Lines of plain words among headings: each must be found whole, in order, on the slides.
    let mut r = Rng(0xdead_beef_cafe_f00d);
    for round in 0..5_000_u32 {
        let mut text = String::new();
        let mut want = Vec::new();
        for i in 0..r.next(30) {
            match r.next(6) {
                0 => text.push_str(&format!("[{} {i}]\n", r.pick(&["Verse", "Bridge", "Tag"]))),
                1 => text.push('\n'),
                _ => {
                    let line = format!(
                        "{} {} {} w{i}",
                        r.pick(&["Wind", "River", "Ọlọ́run"]),
                        r.pick(&["over", "under", "beyond"]),
                        r.pick(&["home", "light"])
                    );
                    text.push_str(&line);
                    text.push('\n');
                    want.push(line);
                }
            }
        }
        let p = parse(&text, &ParseOptions::lines(1 + (round % 4) as u8));
        let got: Vec<&String> = p
            .groups
            .iter()
            .flat_map(|g| g.slides.iter().flat_map(|s| &s.lines))
            .collect();
        assert_eq!(got, want.iter().collect::<Vec<_>>(), "{text}");
        assert_eq!(p.removed, []);
    }
}

#[test]
fn tidy_text_parses_to_the_same_song() {
    let mut r = Rng(0x1234_5678_9abc_def1);
    for round in 0..4_000 {
        let text = garbage(&mut r);
        let first = read(&text);
        let options = ParseOptions {
            extra_headings: first.groups.iter().map(|g| g.name.clone()).collect(),
            ..Default::default()
        };
        let tidy = first.source_text();
        let again = parse(&tidy, &options);
        assert_eq!(first.groups, again.groups, "{round}\n{text:?}\n{tidy}");
        assert_eq!(first.printed, again.printed, "{round}\n{text:?}\n{tidy}");
        assert_eq!(first.order, again.order, "{round}\n{text:?}\n{tidy}");
        assert_eq!(again.removed, [], "{round}\n{text:?}\n{tidy}");
        assert_eq!(first, read(&text), "deterministic");
    }
}

#[test]
fn hostile_sizes_stay_fast() {
    let start = std::time::Instant::now();
    let many: String = (0..60_000)
        .map(|i| format!("[Chorus]\nline {i}\n"))
        .collect();
    assert_eq!(read(&many).groups.len(), 60_000);
    read(&"( [ : ".repeat(100_000));
    read(&"[Chorus: ".repeat(50_000));
    read(&"x2 ".repeat(20_000));
    read(&"\n".repeat(500_000));
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}
