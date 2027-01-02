use super::*;
use crate::parse::{ParseOptions, parse};
use crate::run::{Place, chips, follow, run_playlist, run_song};

const HYMN: &str = "1. Hills of early light\nWake and sing\nTell the valley\nMorning comes\n\nRefrain:\nGlory in the morning\n\n2. Fields of golden rain";

fn song(text: &str) -> Song {
    let s = Song::new("Early Light", &parse(text, &ParseOptions::default()));
    s.check().unwrap();
    s
}

fn order(s: &Song, a: ArrangementId) -> Vec<&str> {
    let items = &s.arrangement(a).unwrap().items;
    items
        .iter()
        .map(|o| s.group(o.group).unwrap().name.as_str())
        .collect()
}

fn id(s: &Song, name: &str) -> GroupId {
    s.groups().iter().find(|g| g.name == name).unwrap().id
}

#[test]
fn new_song_has_one_default_arrangement() {
    let s = song(HYMN);
    assert_eq!(s.arrangements().len(), 1);
    assert_eq!(s.arrangements()[0].name, "Full song");
    assert_eq!(
        order(&s, s.default_arrangement()),
        ["Verse 1", "Refrain", "Verse 2", "Refrain"]
    );
    assert_eq!(s.edited_since_import(), None);
}

#[test]
fn arrangements_add_rename_duplicate_delete() {
    let mut s = song(HYMN);
    let first = s.default_arrangement();
    assert_eq!(s.delete_arrangement(first), Err(SongError::LastArrangement));
    let short = s.add_arrangement("Short").unwrap();
    assert_eq!(s.add_arrangement(" short "), Err(SongError::NameTaken));
    assert_eq!(s.rename_arrangement(short, ""), Err(SongError::BadName));
    let copy = s.duplicate_arrangement(short, "Copy").unwrap();
    s.set_default_arrangement(copy).unwrap();
    s.delete_arrangement(copy).unwrap();
    assert_eq!(s.default_arrangement(), first);
    assert_eq!(
        s.delete_arrangement(copy),
        Err(SongError::NoSuchArrangement)
    );
    s.check().unwrap();
}

#[test]
fn occurrences_insert_move_remove() {
    let mut s = song(HYMN);
    let a = s.default_arrangement();
    let v1 = id(&s, "Verse 1");
    let new = s.append_occurrence(a, v1).unwrap();
    assert!(!s.arrangement(a).unwrap().automatic);
    s.move_occurrence(a, new, 0).unwrap();
    assert_eq!(
        order(&s, a),
        ["Verse 1", "Verse 1", "Refrain", "Verse 2", "Refrain"]
    );
    s.remove_occurrence(a, new).unwrap();
    assert!(s.arrangement(a).unwrap().automatic, "source order again");
    let ids: Vec<_> = s
        .arrangement(a)
        .unwrap()
        .items
        .iter()
        .map(|o| o.id)
        .collect();
    for i in &ids[1..] {
        s.remove_occurrence(a, *i).unwrap();
    }
    assert_eq!(s.remove_occurrence(a, ids[0]), Err(SongError::LastPart));
    s.check().unwrap();
}

#[test]
fn editing_a_group_once_changes_every_occurrence() {
    let mut s = song(HYMN);
    let before = run_song(&s, None);
    s.set_lyrics(
        &s.lyrics
            .replace("Glory in the morning", "Glory at the dawn"),
        2,
    );
    let after = run_song(&s, None);
    let hits = after
        .iter()
        .filter(|r| r.words == "Glory at the dawn")
        .count();
    assert_eq!(hits, 2);
    assert_eq!(before.len(), after.len());
    // Untouched slides keep their identity; the two choruses stay distinct.
    assert_eq!(before[0].key, after[0].key);
    assert_ne!(after[2].key, after[4].key);
}

#[test]
fn repasting_follows_or_keeps_the_order() {
    let mut s = song(HYMN);
    let auto = s.default_arrangement();
    let hand = s.add_arrangement("Short").unwrap();
    let r = id(&s, "Refrain");
    s.insert_occurrence(hand, r, 0).unwrap();
    let only_v2 = s.add_arrangement("Only two").unwrap();
    let v2 = id(&s, "Verse 2");
    s.set_order(only_v2, &[v2]).unwrap();
    let kept = s.arrangement(auto).unwrap().items[0];

    s.set_lyrics("[Verse 1]\nHills\n[Refrain]\nGlory\n[Verse 3]\nSeas", 2);
    assert_eq!(
        order(&s, auto),
        ["Verse 1", "Refrain", "Verse 3", "Refrain"]
    );
    assert_eq!(s.arrangement(auto).unwrap().items[0], kept);
    assert_eq!(
        order(&s, hand),
        ["Refrain", "Verse 1", "Refrain", "Refrain"]
    );
    // Nothing of it was left: back to source order.
    assert_eq!(order(&s, only_v2), order(&s, auto));
    s.check().unwrap();
}

#[test]
fn resplit_keeps_themes_where_the_words_are_unchanged() {
    let mut s = song("[Verse 1]\none a\ntwo b\n\nthree c\n\n[Chorus]\nfour d\nfive e\nsix f");
    s.groups[0].slides[1].theme = Some("night".into());
    s.groups[1].slides[0].theme = Some("gold".into());
    let names: Vec<_> = s.groups.iter().map(|g| (g.id, g.name.clone())).collect();
    assert!(s.resplit(1));
    assert_eq!(s.groups[0].slides[2].theme.as_deref(), Some("night"));
    assert!(s.groups[1].slides.iter().all(|x| x.theme.is_none()));
    let after: Vec<_> = s.groups.iter().map(|g| (g.id, g.name.clone())).collect();
    assert_eq!(names, after);
    assert!(!s.resplit(1));
    // The song's own setting wins over the default.
    s.lines_per_slide = Some(3);
    s.resplit(1);
    assert_eq!(s.groups[1].slides.len(), 1);
    s.check().unwrap();
}

#[test]
fn limits_have_plain_messages() {
    let many: String = (0..101)
        .map(|i| format!("[Verse {i}]\nline {i}\n"))
        .collect();
    let s = Song::new("Many", &parse(&many, &ParseOptions::default()));
    assert_eq!(
        s.check().unwrap_err().to_string(),
        "Too many parts: 101, and 100 is the most."
    );
    let s = Song::new(
        "Long",
        &parse(&"word ".repeat(700), &ParseOptions::default()),
    );
    assert_eq!(
        s.check().unwrap_err().to_string(),
        "A slide in Lyrics is too long: 3499 characters, and 3000 is the most."
    );
    let s = Song::new(
        "Cap",
        &parse(
            &format!("a\n> {}", "x".repeat(501)),
            &ParseOptions::default(),
        ),
    );
    assert!(matches!(
        s.check(),
        Err(SongError::TooLong { limit: 500, .. })
    ));
    let mut s = song("Hello there");
    s.aliases = vec!["x".into(); 31];
    assert!(matches!(
        s.check(),
        Err(SongError::TooMany { limit: 30, .. })
    ));
    let mut s = song("Hello there");
    let (a, g) = (s.default_arrangement(), s.groups()[0].id);
    s.set_order(a, &vec![g; 999]).unwrap();
    s.check().unwrap();
    s.append_occurrence(a, g).unwrap();
    assert!(matches!(
        s.check(),
        Err(SongError::TooMany { limit: 1000, .. })
    ));
    assert_eq!(
        Song::new(" ", &Default::default()).check(),
        Err(SongError::NoTitle)
    );
}

#[test]
fn a_song_ends_in_blank() {
    let mut s = song(HYMN);
    s.caption = Some("Sung softly".into());
    let run = run_song(&s, None);
    let groups: Vec<_> = run.iter().map(|r| r.group.as_str()).collect();
    assert_eq!(
        groups,
        [
            "Verse 1", "Verse 1", "Refrain", "Verse 2", "Refrain", "Blank"
        ]
    );
    let blank = run.last().unwrap();
    assert_eq!((blank.words.as_str(), blank.key.place), ("", Place::Blank));
    assert_eq!((blank.number, blank.total, &blank.caption), (6, 6, &None));
    assert_eq!(run[0].caption.as_deref(), Some("Sung softly"));
    let c: Vec<_> = chips(&run).into_iter().map(|c| c.name).collect();
    assert_eq!(c, ["Verse 1", "Refrain", "Verse 2", "Refrain", "Blank"]);
    let empty = Song::new("Nothing", &Default::default());
    assert_eq!(run_song(&empty, None).len(), 1);
}

#[test]
fn a_playlist_keeps_entries_apart() {
    let mut s = song(HYMN);
    s.theme = Some("song".into());
    s.groups[0].slides[0].theme = Some("slide".into());
    let entry = |theme: Option<&str>| PlaylistEntry {
        id: EntryId::new(),
        item: EntryItem::Song {
            song: s.id,
            arrangement: s.default_arrangement(),
            arrangement_changed: false,
        },
        theme: theme.map(Into::into),
    };
    let text = PlaylistEntry {
        id: EntryId::new(),
        item: EntryItem::Text(QuickText {
            words: "Welcome".into(),
            caption: None,
        }),
        theme: None,
    };
    let mut p = Playlist {
        info: PlaylistInfo {
            id: PlaylistId::new(),
            library: None,
            name: "Sunday".into(),
        },
        entries: vec![text, entry(None), entry(Some("service"))],
    };
    let run = run_playlist(&p, |_| Some(&s));
    assert_eq!(run.len(), 1 + 6 + 6);
    let mut keys: Vec<_> = run.iter().map(|r| r.key).collect();
    keys.dedup();
    let unique: std::collections::HashSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), 13);
    let themes: Vec<_> = run
        .iter()
        .map(|r| r.theme.as_deref().unwrap_or("-"))
        .collect();
    assert_eq!(themes[..3], ["-", "slide", "song"]);
    assert_eq!(themes[7..9], ["slide", "service"]);
    // Reordering keeps every identity.
    p.entries.swap(1, 2);
    let moved = run_playlist(&p, |_| Some(&s));
    assert!(run.iter().all(|r| moved.iter().any(|m| m.key == r.key)));
    assert_eq!(run_playlist(&p, |_| None).len(), 1);
}

#[test]
fn preview_follows_the_same_words() {
    let mut s = song(HYMN);
    let old = run_song(&s, None);
    let short = s.add_arrangement("Short").unwrap();
    let r = id(&s, "Refrain");
    s.set_order(short, &[r]).unwrap();
    let new = run_song(&s, Some(short));
    // The second refrain → the only refrain; a verse that is not sung → the first slide.
    assert_eq!(follow(&old, old[4].key, &new), Some(new[0].key));
    assert_eq!(follow(&old, old[3].key, &new), Some(new[0].key));
    assert_eq!(follow(&old, old[5].key, &new), Some(new[1].key));
    // The words changed: the group's first slide.
    s.set_lyrics(&s.lyrics.replace("Tell the valley", "Tell the city"), 2);
    let edited = run_song(&s, None);
    assert_eq!(follow(&old, old[1].key, &edited), Some(edited[0].key));
}

#[test]
fn damaged_structure_is_found() {
    let good = song(HYMN);
    let mut s = good.clone();
    s.default_arrangement = ArrangementId::new();
    assert!(matches!(s.check(), Err(SongError::Damaged(_))));
    let mut s = good.clone();
    s.arrangements[0].items[0].group = GroupId(9_999);
    assert!(matches!(s.check(), Err(SongError::Damaged(_))));
    let mut s = good.clone();
    s.groups[1].id = s.groups[0].id;
    assert!(matches!(s.check(), Err(SongError::Damaged(_))));
    let mut s = good;
    s.next_id = 1;
    assert!(matches!(s.check(), Err(SongError::Damaged(_))));
}
