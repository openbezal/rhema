//! End-to-end build from the real v0.3.x `data/rhema.db`, when it is present.
//!
//! The legacy DB is not in git. The test looks for `$RHEMA_LEGACY_DB`, else `data/rhema.db` in
//! the repo root or any ancestor of this crate (so it also works from a git worktree), and
//! passes without checking anything when there is none. It is `#[ignore]`d because it builds a
//! ~100 MB DB twice: run it with
//! `cargo test -p bible-build --release --test legacy_db -- --ignored --nocapture`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use bible_build::legacy::LegacyDb;
use bible_build::spec::LEGACY_SPEC;
use bible_build::{BuildOptions, Outcome, build, sha256_file};
use rhema_bible::{BibleDb, VerseStore};
use rhema_core::{PassageRef, TranslationCode, VerseLookup};
use rusqlite::{Connection, OpenFlags};

fn find_up(rel: &str) -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().map(|a| a.join(rel)).find(|p| p.is_file())
}

fn code(s: &str) -> TranslationCode {
    TranslationCode::new(s).unwrap()
}
fn r(b: u8, c: u16, v: u16) -> PassageRef {
    PassageRef::new(b, c, v).unwrap()
}

const KJV_JOHN_3_16: &str =
    "For God so loved the world, that he gave his only begotten Son, that whosoever believeth in him should not perish, but have everlasting life.";

#[test]
#[ignore = "builds the full Bible DB twice; run with --ignored (see module docs)"]
fn builds_v1_db_from_legacy() {
    let Some(legacy) = std::env::var_os("RHEMA_LEGACY_DB").map(PathBuf::from).or_else(|| find_up("data/rhema.db")) else {
        eprintln!("legacy data/rhema.db not found; nothing to check");
        return;
    };
    let xrefs = find_up("data/cross-refs/cross_references.txt");
    let legacy_sha = sha256_file(&legacy).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("rhema.db");
    let source = LegacyDb::new(&legacy);
    let opts = |out: &Path| BuildOptions {
        source: &source,
        spec_text: LEGACY_SPEC,
        cross_references: xrefs.clone(),
        out: out.to_owned(),
        force: false,
    };

    let t = Instant::now();
    let rep = build(&opts(&out)).unwrap();
    eprintln!(
        "build: load {:.2}s validate {:.2}s write {:.2}s total {:.2}s, {} cross references",
        rep.load.as_secs_f64(),
        rep.validate.as_secs_f64(),
        rep.write.as_secs_f64(),
        t.elapsed().as_secs_f64(),
        rep.cross_references
    );
    assert_eq!(rep.outcome, Outcome::Built);

    let t = Instant::now();
    let db = BibleDb::open(&out).unwrap();
    let kjv = db.load_translation(&code("KJV")).unwrap();
    let amp = db.load_translation(&code("AMP")).unwrap();
    eprintln!("open + validate + load KJV and AMP: {:.3}s", t.elapsed().as_secs_f64());

    // John 3:16 KJV is the KJV text.
    assert_eq!(kjv.text(r(43, 3, 16)).as_deref(), Some(KJV_JOHN_3_16));

    // The AMP/KJV id mix-up cannot happen: in the legacy file id 1 is AMP. The new DB has no
    // numeric translation ids at all, and KJV/AMP texts match the legacy rows selected by code.
    let legacy_conn = Connection::open_with_flags(
        rhema_bible::immutable_uri(&legacy).unwrap(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap();
    let id1: String = legacy_conn.query_row("SELECT abbreviation FROM translations WHERE id = 1", [], |r| r.get(0)).unwrap();
    assert_eq!(id1, "AMP", "precondition: legacy id 1 is AMP");
    let legacy_text = |abbr: &str| -> String {
        legacy_conn
            .query_row(
                "SELECT v.text FROM verses v JOIN translations t ON t.id = v.translation_id
                 WHERE t.abbreviation = ?1 AND v.book_number = 43 AND v.chapter = 3 AND v.verse = 16",
                [abbr],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(amp.text(r(43, 3, 16)).as_deref(), Some(legacy_text("AMP").as_str()));
    assert_ne!(legacy_text("AMP"), KJV_JOHN_3_16);
    let new_conn = Connection::open_with_flags(
        rhema_bible::immutable_uri(&out).unwrap(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap();
    let cols: Vec<String> = new_conn
        .prepare("SELECT name FROM pragma_table_info('translations')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!cols.iter().any(|c| c == "id"), "no numeric translation id in v1: {cols:?}");
    let first: String = new_conn.query_row("SELECT code FROM translations ORDER BY sort_order LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(first, "AMP", "sort order follows the spec");

    // Verse counts per translation are the pinned ones.
    let counts: Vec<(String, u32)> = db.catalog().translations.iter().map(|t| (t.code.to_string(), t.verse_count)).collect();
    assert!(counts.contains(&("KJV".into(), 31102)) && counts.contains(&("BSRK".into(), 31087)), "{counts:?}");

    // Omission placeholders are never text.
    let esv = db.load_translation(&code("ESV")).unwrap();
    assert_eq!(esv.text(r(40, 17, 21)), None);
    assert!(kjv.text(r(40, 17, 21)).is_some());

    // Versification: Ps 119 has 176 verses; 3 John 1:15 exists in some translation.
    let store = VerseStore::new(db.catalog().clone());
    assert_eq!(store.max_verse(19, 119), Some(176));
    assert_eq!(store.max_verse(64, 1), Some(15));

    // Cross-references: Gen 1:1 → John 1:1–3 as a range (DATA-19, A14).
    if xrefs.is_some() {
        let x = db.cross_references(r(1, 1, 1)).unwrap();
        assert!(x.iter().any(|x| x.start() == r(43, 1, 1) && x.end() == r(43, 1, 3)), "{x:?}");
        assert!(x.iter().all(|x| x.votes >= 0));
        assert!(x.windows(2).all(|w| w[0].votes >= w[1].votes));
    } else {
        eprintln!("cross_references.txt not found; cross-reference checks skipped");
    }

    // Search: A11 and A13.
    let t = Instant::now();
    let en = db.catalog().codes_for_language("en");
    assert_eq!(en.len(), 7);
    let hits = db.search_transcript("for god so loved the world", &en, 10).unwrap();
    eprintln!("transcript search over 7 translations: {:.3}s", t.elapsed().as_secs_f64());
    assert_eq!(hits.len(), 10);
    assert_eq!(hits.iter().filter(|h| h.verse.passage == r(43, 3, 16)).count(), 1);
    assert_eq!(hits[0].verse.passage, r(43, 3, 16));
    let yo = db.search_typed("Olorun", &code("OYCB"), 5).unwrap();
    assert_eq!(yo.len(), 5);
    assert!(yo.iter().all(|h| h.text.contains("Ọlọ́run") || h.text.to_lowercase().contains("ọlọ́run")), "{yo:?}");
    db.search_typed(r#""love" NEAR(-x)"#, &code("KJV"), 10).unwrap();

    // The legacy file is never modified.
    assert_eq!(sha256_file(&legacy).unwrap(), legacy_sha);

    // Determinism (DATA-06): a second build is byte-identical.
    let t = Instant::now();
    let out2 = dir.path().join("again.db");
    build(&opts(&out2)).unwrap();
    eprintln!("second build: {:.2}s", t.elapsed().as_secs_f64());
    assert_eq!(sha256_file(&out).unwrap(), sha256_file(&out2).unwrap());
    // And an identical rerun over the first output is skipped (DATA-07).
    assert_eq!(build(&opts(&out)).unwrap().outcome, Outcome::UpToDate);
}
