//! Tests against a tiny fixture DB written here in the v1 schema.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rhema_core::{Passage, PassageRef, TranslationCode, VerseLookup, canon};
use rusqlite::{Connection, params};

use crate::schema::{MANIFEST_KEY, MANIFEST_VERSION, Manifest, ManifestTranslation, SCHEMA_SQL, SCHEMA_VERSION};
use crate::store::Builder;
use crate::{BibleDb, BibleError, ScoreKind, Tier, VerseStore};

const YO_GEN_1_1: &str = "Ní ìbẹ̀rẹ̀ ohun gbogbo Ọlọ́run dá àwọn ọ̀run àti ayé.";

fn code(s: &str) -> TranslationCode {
    TranslationCode::new(s).unwrap()
}
fn r(b: u8, c: u16, v: u16) -> PassageRef {
    PassageRef::new(b, c, v).unwrap()
}

type Verse = (u8, u16, u16, &'static str);

fn fixture_translations() -> Vec<(&'static str, &'static str, Vec<Verse>)> {
    vec![
        ("KJV", "en", vec![
            (1, 1, 1, "In the beginning God created the heaven and the earth."),
            (19, 119, 176, "I have gone astray like a lost sheep; seek thy servant."),
            (40, 17, 21, "Howbeit this kind goeth not out but by prayer and fasting."),
            (43, 3, 16, "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life."),
            (43, 3, 17, "For God sent not his Son into the world to condemn the world; but that the world through him might be saved."),
            (45, 3, 23, "For all have sinned, and come short of the glory of God;"),
        ]),
        ("ESV", "en", vec![
            (1, 1, 1, "In the beginning, God created the heavens and the earth."),
            (40, 17, 21, ""),
            (40, 17, 22, "As they were gathering in Galilee, Jesus said to them,"),
            (43, 3, 16, "For God so loved the world, that he gave his only Son, that whoever believes in him should not perish but have eternal life."),
            (43, 3, 18, "Whoever believes in him is not condemned, but whoever does not believe is condemned already, \"love\" NEAR."),
        ]),
        ("OYCB", "yo", vec![
            (1, 1, 1, YO_GEN_1_1),
            (43, 3, 16, "Nítorí Ọlọ́run fẹ́ aráyé tó bẹ́ẹ̀ gẹ́ẹ́ tí ó fi Ọmọ bíbí rẹ̀ kan ṣoṣo fúnni."),
        ]),
    ]
}

/// Writes the fixture DB. `tamper` runs on the open connection before it is closed.
fn write_fixture(path: &Path, tamper: impl FnOnce(&Connection)) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(SCHEMA_SQL).unwrap();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION).unwrap();
    let mut manifest = Manifest {
        version: MANIFEST_VERSION,
        tool: "test".into(),
        schema_sha256: "x".into(),
        spec_sha256: "x".into(),
        translations: Vec::new(),
        cross_references_sha256: None,
    };
    conn.execute_batch("BEGIN").unwrap();
    let mut id = 0i64;
    for (order, (c, lang, verses)) in fixture_translations().into_iter().enumerate() {
        conn.execute(
            "INSERT INTO translations VALUES (?1, ?2, NULL, ?3, 'test', 0, ?4, ?5, ?6)",
            params![c, format!("{c} title"), lang, format!("licenses/{c}-NOTICE.txt"), order as i64, verses.len() as i64],
        )
        .unwrap();
        for b in canon::BOOKS.iter() {
            let name = if c == "OYCB" && b.number == 43 { "Jòhánù" } else { b.english };
            conn.execute("INSERT INTO books VALUES (?1, ?2, ?3, ?4)", params![c, b.number, name, b.usfm]).unwrap();
        }
        for (b, ch, v, text) in &verses {
            id += 1;
            conn.execute("INSERT INTO verses VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![id, c, b, ch, v, text]).unwrap();
        }
        manifest.translations.push(ManifestTranslation {
            code: c.into(),
            inputs: Default::default(),
            verses: verses.len() as u32,
            text_sha256: "x".into(),
        });
    }
    conn.execute_batch(
        "INSERT INTO verses_fts(verses_fts) VALUES ('rebuild');
         INSERT INTO chapter_max_verse SELECT book_number, chapter, MAX(verse) FROM verses GROUP BY 1, 2;
         INSERT INTO cross_references VALUES (1,1,1, 58,11,3,11,3, 50);
         INSERT INTO cross_references VALUES (1,1,1, 43,1,1,1,3, 361);
         INSERT INTO cross_references VALUES (1,1,1, 19,96,5,96,5, 59);
         INSERT INTO cross_references VALUES (1,1,1, 19,33,6,33,6, 50);
         INSERT INTO cross_references VALUES (1,1,1, 66,4,11,4,11, -3);
         INSERT INTO cross_references VALUES (43,3,16, 40,5,1,7,29, 4);",
    )
    .unwrap();
    conn.execute("INSERT INTO rhema_metadata VALUES (?1, ?2)", params![MANIFEST_KEY, serde_json::to_string(&manifest).unwrap()])
        .unwrap();
    conn.execute_batch("COMMIT").unwrap();
    tamper(&conn);
}

fn fixture_in(dir: &Path) -> PathBuf {
    let p = dir.join("rhema.db");
    write_fixture(&p, |_| {});
    p
}

fn sidecars(p: &Path) -> Vec<PathBuf> {
    ["-wal", "-shm", "-journal"]
        .iter()
        .map(|s| PathBuf::from(format!("{}{s}", p.display())))
        .filter(|p| p.exists())
        .collect()
}

#[test]
fn opens_immutable_without_sidecar_files() {
    let dir = tempfile::tempdir().unwrap();
    // Spaces, percent and hash must survive the file: URI.
    let sub = dir.path().join("Rhema data %20 #1");
    std::fs::create_dir(&sub).unwrap();
    let p = fixture_in(&sub);
    let before = std::fs::read(&p).unwrap();
    let db = BibleDb::open(&p).unwrap();
    let other = db.connect_another().unwrap();
    let kjv = db.load_translation(&code("KJV")).unwrap();
    assert!(kjv.text(r(43, 3, 16)).is_some());
    other.search_typed("loved", &code("KJV"), 5).unwrap();
    db.cross_references(r(1, 1, 1)).unwrap();
    assert!(sidecars(&p).is_empty(), "{:?}", sidecars(&p));
    drop((db, other));
    assert!(sidecars(&p).is_empty());
    assert_eq!(std::fs::read(&p).unwrap(), before, "the file is never written");
}

#[test]
fn catalog_lists_translations_by_sort_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let codes: Vec<_> = db.catalog().translations.iter().map(|t| t.code.as_str().to_owned()).collect();
    assert_eq!(codes, ["KJV", "ESV", "OYCB"]);
    assert_eq!(db.catalog().codes_for_language("en"), [code("KJV"), code("ESV")]);
    assert_eq!(db.catalog().get(&code("OYCB")).unwrap().notice_file, "licenses/OYCB-NOTICE.txt");
}

fn open_tampered(tamper: impl FnOnce(&Connection)) -> BibleError {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("rhema.db");
    write_fixture(&p, tamper);
    BibleDb::open(&p).unwrap_err()
}

#[test]
fn rejects_damaged_or_unsupported_databases() {
    let e = open_tampered(|c| c.execute_batch("DROP TABLE rhema_metadata").unwrap());
    assert!(e.is_damaged(), "{e}");
    let e = open_tampered(|c| c.pragma_update(None, "user_version", 2).unwrap());
    assert!(e.is_damaged() && e.to_string().contains("schema version 2"), "{e}");
    let e = open_tampered(|c| {
        c.execute("DELETE FROM verses WHERE translation_code = 'KJV' AND book_number = 45", []).unwrap();
    });
    assert!(e.is_damaged() && e.to_string().contains("KJV"), "{e}");
    let e = open_tampered(|c| c.execute("UPDATE rhema_metadata SET value = '{}'", []).map(|_| ()).unwrap());
    assert!(e.is_damaged(), "{e}");
    let e = open_tampered(|c| {
        let m = r#"{"version":3,"tool":"t","schema_sha256":"","spec_sha256":"","translations":[],"cross_references_sha256":null}"#;
        c.execute("UPDATE rhema_metadata SET value = ?1", [m]).unwrap();
    });
    assert!(e.is_damaged() && e.to_string().contains("manifest version 3"), "{e}");

    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("rhema.db");
    std::fs::write(&junk, b"this is not sqlite at all, not even close......................................").unwrap();
    assert!(BibleDb::open(&junk).unwrap_err().is_damaged());
    assert!(BibleDb::open(dir.path().join("missing.db")).unwrap_err().is_damaged());
}

#[test]
fn a_database_missing_tables_is_damaged_not_a_query_error() {
    // DATA-16: every validation failure disables Bible features with the reinstall message. A
    // file that has `rhema_metadata` but lost another table used to surface as a plain SQL error.
    for table in ["translations", "verses", "chapter_max_verse"] {
        let e = open_tampered(|c| c.execute_batch(&format!("PRAGMA foreign_keys = OFF; DROP TABLE {table}")).unwrap());
        assert!(e.is_damaged(), "{table}: {e}");
    }
    let e = open_tampered(|c| c.execute("UPDATE translations SET verse_count = 'many' WHERE code = 'KJV'", []).map(|_| ()).unwrap());
    assert!(e.is_damaged(), "{e}");
}

#[test]
fn lookups_keep_identity_and_never_substitute() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let kjv = db.load_translation(&code("KJV")).unwrap();
    let esv = db.load_translation(&code("ESV")).unwrap();
    assert!(kjv.text(r(43, 3, 16)).unwrap().starts_with("For God so loved the world, that he gave his only begotten"));
    assert!(esv.text(r(43, 3, 16)).unwrap().contains("only Son"));
    // Absent in ESV: missing, never KJV's text.
    assert_eq!(esv.text(r(43, 3, 17)), None);
    // Omission placeholder: never shown as (empty) text.
    assert_eq!(esv.text(r(40, 17, 21)), None);
    assert!(kjv.text(r(40, 17, 21)).is_some());
    // Chapter listing shows the placeholder number without text.
    let ch = esv.chapter(40, 17).unwrap();
    assert_eq!(ch.iter().map(|v| (v.verse, v.text.is_some())).collect::<Vec<_>>(), [(21, false), (22, true)]);
    assert_eq!(esv.chapter(40, 18), None);
    assert_eq!(kjv.chapter(43, 22), None, "outside the canon");
    assert_eq!(kjv.chapter_count(43), 3);
    // Passage lookups return only verses the translation has.
    let p = Passage::range(r(43, 3, 16), 18).unwrap();
    assert_eq!(kjv.passage(&p).iter().map(|(r, _)| r.verse).collect::<Vec<_>>(), [16, 17]);
    assert_eq!(esv.passage(&p).iter().map(|(r, _)| r.verse).collect::<Vec<_>>(), [16, 18]);
    assert!(esv.passage(&Passage::verse(r(40, 17, 21))).is_empty());
    assert!(matches!(db.load_translation(&code("NIV")), Err(BibleError::NotInstalled(_))));
}

#[test]
fn the_file_and_memory_give_the_same_verses() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    for (name, _, verses) in fixture_translations() {
        let c = code(name);
        let t = db.load_translation(&c).unwrap();
        // Every place around the verses there are, in whole chapters and beside them.
        for (b, ch, v, _) in &verses {
            for v in 1..=v + 2 {
                let at = PassageRef { book: *b, chapter: *ch, verse: v };
                let has = verses.iter().find(|x| (x.0, x.1, x.2) == (*b, *ch, v)).map(|x| x.3).filter(|t| !t.is_empty());
                assert_eq!(t.text(at).as_deref(), has, "{name} {at:?}");
                assert_eq!(db.text(&c, at).unwrap().as_deref(), has, "{name} {at:?}");
            }
        }
        let all: Vec<&str> = verses.iter().map(|v| v.3).filter(|t| !t.is_empty()).collect();
        assert_eq!(t.texts().collect::<Vec<_>>(), all);
        for book in [0, 1, 43, 66, 67] {
            assert_eq!(db.book_name(&c, book).unwrap().as_deref(), t.book_name(book));
        }
        for outside in [(0, 1, 1), (67, 1, 1), (43, 0, 1), (43, 22, 1), (43, 3, 0)] {
            assert_eq!(t.text(PassageRef { book: outside.0, chapter: outside.1, verse: outside.2 }), None);
        }
    }
}

#[test]
fn verses_are_taken_in_order_and_only_inside_the_canon() {
    let mut b = Builder::new();
    assert!(b.push(1, 2, 3, "one"));
    for (book, chapter, verse) in [(0, 1, 1), (67, 1, 1), (1, 51, 1), (1, 0, 1), (1, 2, 0), (1, 2, 3), (1, 2, 2), (1, 1, 9)] {
        assert!(!b.push(book, chapter, verse, "no"), "{book} {chapter}:{verse}");
    }
    assert!(b.push(1, 2, 5, " ") && b.push(66, 22, 21, "last"));
    let info = crate::TranslationInfo {
        code: code("KJV"),
        title: String::new(),
        native_title: None,
        language: String::new(),
        license: String::new(),
        public_domain: true,
        notice_file: String::new(),
        sort_order: 0,
        verse_count: 3,
    };
    let t = b.finish(info, Vec::new()).unwrap();
    assert_eq!(t.texts().collect::<Vec<_>>(), ["one", "last"]);
    // Absent verses are not listed; the placeholder is, without text.
    let listed: Vec<_> = t.chapter(1, 2).unwrap().into_iter().map(|v| (v.verse, v.text)).collect();
    assert_eq!(listed, [(3, Some("one".into())), (5, None)]);
    assert_eq!((t.chapter(1, 1), t.chapter(1, 3)), (None, None));
    assert_eq!((t.chapter_count(1), t.chapter_count(2), t.chapter_count(66)), (2, 0, 22));
}

#[test]
fn book_names_are_per_translation() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let yo = db.load_translation(&code("OYCB")).unwrap();
    let kjv = db.load_translation(&code("KJV")).unwrap();
    assert_eq!(yo.book_name(43), Some("Jòhánù"));
    assert_eq!(kjv.book_name(43), Some("John"));
    assert_eq!(kjv.book_abbreviation(43), Some("JHN"));
    assert_eq!(yo.label(&Passage::range(r(43, 3, 16), 18).unwrap()), "Jòhánù 3:16–18");
    assert_eq!(kjv.book_name(67), None);
}

#[test]
fn verse_store_pins_primary_and_secondary_and_evicts_lru() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let mut store = VerseStore::with_lru(db.catalog().clone(), 1);
    for c in ["KJV", "ESV", "OYCB"] {
        assert!(store.has_translation(&code(c)));
    }
    assert!(!store.has_translation(&code("NIV")));
    // Not resident yet: reads as missing.
    assert_eq!(store.text(&code("KJV"), r(43, 3, 16)), None);

    store.insert(db.load_translation(&code("KJV")).unwrap());
    store.set_primary(code("KJV"));
    store.insert(db.load_translation(&code("ESV")).unwrap());
    store.set_secondary(Some(code("ESV")));
    store.insert(db.load_translation(&code("OYCB")).unwrap());
    assert!(store.text(&code("KJV"), r(43, 3, 16)).unwrap().contains("begotten"));
    assert!(store.text(&code("ESV"), r(43, 3, 16)).unwrap().contains("only Son"));
    assert_eq!(store.text(&code("OYCB"), r(1, 1, 1)).as_deref(), Some(YO_GEN_1_1));

    // Clearing the secondary moves ESV into the LRU (capacity 1), evicting OYCB.
    store.set_secondary(None);
    assert!(store.is_resident(&code("ESV")));
    assert!(!store.is_resident(&code("OYCB")));
    assert!(store.is_resident(&code("KJV")), "primary is pinned");
    // Switching primary to ESV unpins KJV into the LRU.
    store.set_primary(code("ESV"));
    assert!(store.is_resident(&code("KJV")) && store.is_resident(&code("ESV")));
    store.insert(db.load_translation(&code("OYCB")).unwrap());
    assert!(!store.is_resident(&code("KJV")) && store.is_resident(&code("ESV")));
}

#[test]
fn versification_is_the_max_over_translations() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let store = VerseStore::new(db.catalog().clone());
    assert_eq!(store.max_verse(19, 119), Some(176));
    assert_eq!(store.max_verse(43, 3), Some(18), "ESV has 3:18, KJV stops at 3:17");
    assert_eq!(store.max_verse(40, 17), Some(22));
    assert_eq!(store.max_verse(2, 1), None);
}

#[test]
fn cross_references_keep_ranges_and_order() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let x = db.cross_references(r(1, 1, 1)).unwrap();
    let got: Vec<_> = x.iter().map(|x| (x.book, x.chapter_start, x.verse_start, x.verse_end, x.votes)).collect();
    // Votes descending, then canonical order (Ps 33:6 before Heb 11:3 at 50 votes); -3 dropped.
    assert_eq!(got, [(43, 1, 1, 3, 361), (19, 96, 5, 5, 59), (19, 33, 6, 6, 50), (58, 11, 3, 3, 50)]);
    assert!(x[0].is_range() && !x[1].is_range());
    let x = db.cross_references(r(43, 3, 16)).unwrap();
    assert_eq!((x[0].start(), x[0].end()), (r(40, 5, 1), r(40, 7, 29)), "ranges may cross chapters");
    assert!(db.cross_references(r(2, 1, 1)).unwrap().is_empty());
}

#[test]
fn typed_search_is_literal_and_primary_only() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let kjv = code("KJV");
    let hits = db.search_typed("so loved world", &kjv, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].verse.translation, kjv);
    assert_eq!(hits[0].verse.passage, r(43, 3, 16));
    assert_eq!(hits[0].score_kind, ScoreKind::FtsRank);
    assert_eq!(hits[0].tier, Tier::Typed);
    assert!(hits[0].score < 0.0, "raw bm25, not a percentage");

    // FTS syntax is literal text (acceptance A10): no error.
    for q in [r#""love" NEAR(-x)"#, "NEAR(", "a OR", "*", "-world", "col:umn", "\"", "^loved", "AND", "NOT"] {
        db.search_typed(q, &kjv, 10).unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let esv = db.search_typed(r#""love" NEAR"#, &code("ESV"), 10).unwrap();
    assert_eq!(esv.iter().map(|h| h.verse.passage).collect::<Vec<_>>(), [r(43, 3, 18)]);
    assert!(db.search_typed("   ", &kjv, 10).unwrap().is_empty());
    assert!(matches!(db.search_typed("x", &code("NIV"), 10), Err(BibleError::NotInstalled(_))));
}

#[test]
fn transcript_search_dedups_before_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let en = [code("KJV"), code("ESV")];
    let hits = db.search_transcript("for god so loved the world", &en, 10).unwrap();
    let john = hits.iter().filter(|h| h.verse.passage == r(43, 3, 16)).count();
    assert_eq!(john, 1, "one verse in two translations takes one slot");
    assert!(hits[0].phrase_match && hits[0].tier == Tier::Phrase);
    assert_eq!(hits[0].verse.passage, r(43, 3, 16));
    // Later tiers fill the rest with distinct verses; no duplicates anywhere.
    let mut seen = std::collections::HashSet::new();
    assert!(hits.iter().all(|h| seen.insert(h.verse.passage)));
    assert!(hits.iter().skip(1).all(|h| !h.phrase_match));
    assert!(hits.len() > 1);

    let one = db.search_transcript("for god so loved the world", &en, 1).unwrap();
    assert_eq!(one.len(), 1);

    // "all have sinned" keeps "all" (DATA-23) and reaches Rom 3:23 through the AND tier as well.
    let hits = db.search_transcript("all have sinned", &en, 5).unwrap();
    assert_eq!(hits[0].verse.passage, r(45, 3, 23));
    assert!(db.search_transcript("the of and", &en, 5).unwrap().is_empty());
    assert!(db.search_transcript(r#"love" NEAR(-x) OR *"#, &en, 5).is_ok());
}

#[test]
fn yoruba_search_ignores_tone_marks() {
    let dir = tempfile::tempdir().unwrap();
    let db = BibleDb::open(fixture_in(dir.path())).unwrap();
    let yo = code("OYCB");
    for q in ["Olorun", "olorun", "Ọlọ́run", "O\u{0323}lo\u{0323}\u{0301}run", "ibere ohun gbogbo"] {
        let hits = db.search_typed(q, &yo, 10).unwrap();
        assert!(hits.iter().any(|h| h.verse.passage == r(1, 1, 1)), "{q} → {hits:?}");
    }
    let hits = db.search_transcript("Olorun da awon orun ati aye", std::slice::from_ref(&yo), 5).unwrap();
    assert_eq!(hits[0].verse.passage, r(1, 1, 1));
    assert!(hits[0].phrase_match);
    // Stored text keeps its marks.
    assert_eq!(&*hits[0].text, YO_GEN_1_1);
}

#[test]
fn verse_store_is_shareable() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<VerseStore>();
    assert_send_sync::<Arc<crate::Translation>>();
    fn assert_send<T: Send>() {}
    assert_send::<BibleDb>();
}
