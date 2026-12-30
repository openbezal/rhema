//! Builds from a tiny legacy-format fixture written here.

use std::path::{Path, PathBuf};

use rhema_bible::BibleDb;
use rhema_core::{PassageRef, TranslationCode, canon};
use rusqlite::{Connection, params};

use crate::legacy::LegacyDb;
use crate::{BuildError, BuildOptions, Outcome, build};

const LEGACY_SCHEMA: &str = "
CREATE TABLE translations (id INTEGER PRIMARY KEY AUTOINCREMENT, abbreviation TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL, language TEXT NOT NULL, license TEXT NOT NULL,
  is_copyrighted INTEGER NOT NULL DEFAULT 0, is_downloaded INTEGER NOT NULL DEFAULT 1);
CREATE TABLE books (id INTEGER PRIMARY KEY AUTOINCREMENT, translation_id INTEGER NOT NULL,
  book_number INTEGER NOT NULL, name TEXT NOT NULL, abbreviation TEXT NOT NULL, testament TEXT NOT NULL);
CREATE TABLE verses (id INTEGER PRIMARY KEY AUTOINCREMENT, translation_id INTEGER NOT NULL,
  book_id INTEGER NOT NULL, book_number INTEGER NOT NULL, book_name TEXT NOT NULL,
  book_abbreviation TEXT NOT NULL, chapter INTEGER NOT NULL, verse INTEGER NOT NULL, text TEXT NOT NULL);
";

/// Legacy fixture: id 1 is AMP and id 3 is KJV, as in the real file, so any id-based mapping
/// would show up. Every chapter has verse 1; John 3:16 is added with distinct text.
fn legacy_fixture(path: &Path, edit: impl FnOnce(&Connection)) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(LEGACY_SCHEMA).unwrap();
    conn.execute_batch("BEGIN").unwrap();
    for (id, code, lang, copyrighted) in [(1, "AMP", "en", 1), (2, "OYCB", "yo", 1), (3, "KJV", "en", 0)] {
        conn.execute(
            "INSERT INTO translations (id, abbreviation, title, language, license) VALUES (?1, ?2, ?3, ?4, 'x')",
            params![id, code, format!("{code} Bible"), lang],
        )
        .unwrap();
        conn.execute("UPDATE translations SET is_copyrighted = ?1 WHERE id = ?2", params![copyrighted, id]).unwrap();
        for b in canon::BOOKS.iter() {
            let name = if code == "OYCB" && b.number == 43 { "Jòhánù" } else { b.english };
            conn.execute(
                "INSERT INTO books (translation_id, book_number, name, abbreviation, testament) VALUES (?1, ?2, ?3, ?4, 'x')",
                params![id, b.number, name, b.usfm],
            )
            .unwrap();
            for ch in 1..=b.chapters {
                let text = format!("{code} {} {ch}:1", b.english);
                // book_id deliberately wrong: it must be ignored.
                conn.execute(
                    "INSERT INTO verses (translation_id, book_id, book_number, book_name, book_abbreviation, chapter, verse, text)
                     VALUES (?1, 999, ?2, 'wrong', 'wrong', ?3, 1, ?4)",
                    params![id, b.number, ch, text],
                )
                .unwrap();
            }
        }
        let john = match code {
            "KJV" => "For God so loved the world, that he gave his only begotten Son",
            "AMP" => "For God so [greatly] loved and dearly prized the world",
            _ => "Nítorí Ọlọ́run fẹ́ aráyé tó bẹ́ẹ̀ gẹ́ẹ́",
        };
        conn.execute(
            "INSERT INTO verses (translation_id, book_id, book_number, book_name, book_abbreviation, chapter, verse, text)
             VALUES (?1, 0, 43, 'John', 'Jn', 3, 16, ?2)",
            params![id, john],
        )
        .unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();
    edit(&conn);
}

fn counts(extra_john: u32) -> Vec<u32> {
    canon::BOOKS.iter().map(|b| u32::from(b.chapters) + if b.number == 43 { extra_john } else { 0 }).collect()
}

fn spec_json(codes: &[(&str, &str)], allowed_empty: &str, xref_pin: Option<&str>) -> String {
    let c = counts(1);
    let total: u32 = c.iter().sum();
    let ts: Vec<String> = codes
        .iter()
        .map(|(code, lang)| {
            format!(
                r#"{{"code":"{code}","language":"{lang}","verses":{total},"book_verse_counts":{c:?},"allowed_empty":{allowed_empty}}}"#
            )
        })
        .collect();
    let xr = xref_pin.map_or(String::new(), |h| format!(r#","cross_references":{{"file":"x","source":"x","sha256":"{h}"}}"#));
    format!(r#"{{"version":1,"kind":"legacy_db","translations":[{}]{xr}}}"#, ts.join(","))
}

const SPEC_CODES: &[(&str, &str)] = &[("KJV", "en"), ("AMP", "en"), ("OYCB", "yo")];

struct Fixture {
    dir: tempfile::TempDir,
    legacy: PathBuf,
}

impl Fixture {
    fn new(edit: impl FnOnce(&Connection)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("legacy.db");
        legacy_fixture(&legacy, edit);
        Self { dir, legacy }
    }
    fn out(&self, name: &str) -> PathBuf {
        self.dir.path().join("out").join(name)
    }
    fn build(&self, spec: &str, out: &Path, xrefs: Option<PathBuf>, force: bool) -> Result<crate::BuildReport, BuildError> {
        let src = LegacyDb::new(&self.legacy);
        build(&BuildOptions { source: &src, spec_text: spec, cross_references: xrefs, out: out.to_owned(), force })
    }
}

fn code(s: &str) -> TranslationCode {
    TranslationCode::new(s).unwrap()
}
fn r(b: u8, c: u16, v: u16) -> PassageRef {
    PassageRef::new(b, c, v).unwrap()
}
fn temps_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(".rhema-build-")).collect())
        .unwrap_or_default()
}

#[test]
fn builds_by_code_never_by_id() {
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    let rep = f.build(&spec_json(SPEC_CODES, "[]", None), &out, None, false).unwrap();
    assert_eq!(rep.outcome, Outcome::Built);
    let db = BibleDb::open(&out).unwrap();
    // Sort order comes from the spec, not from legacy ids.
    let order: Vec<_> = db.catalog().translations.iter().map(|t| t.code.as_str().to_owned()).collect();
    assert_eq!(order, ["KJV", "AMP", "OYCB"]);
    let kjv = db.load_translation(&code("KJV")).unwrap();
    let amp = db.load_translation(&code("AMP")).unwrap();
    assert!(kjv.text(r(43, 3, 16)).unwrap().contains("only begotten Son"));
    assert!(amp.text(r(43, 3, 16)).unwrap().contains("[greatly]"));
    assert_eq!(kjv.text(r(1, 1, 1)).as_deref(), Some("KJV Genesis 1:1"));
    let yo = db.load_translation(&code("OYCB")).unwrap();
    assert_eq!(yo.book_name(43), Some("Jòhánù"));
    let info = db.catalog().get(&code("KJV")).unwrap();
    assert!(info.public_domain && info.notice_file == "licenses/KJV-NOTICE.txt");
    assert!(!db.catalog().get(&code("AMP")).unwrap().public_domain);
    // Versification, canon and metadata are present.
    let store = rhema_bible::VerseStore::new(db.catalog().clone());
    assert_eq!(rhema_core::VerseLookup::max_verse(&store, 43, 3), Some(16));
    assert_eq!(rhema_core::VerseLookup::max_verse(&store, 19, 119), Some(1));
    assert_eq!(db.manifest().translations.len(), 3);
    assert_eq!(db.manifest().cross_references_sha256, None);
    let conn = Connection::open(&out).unwrap();
    let (n, osis): (i64, String) = conn.query_row("SELECT COUNT(*), MAX(CASE WHEN book_number = 43 THEN osis END) FROM canon", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((n, osis.as_str()), (66, "John"));
    let journal: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_ne!(journal, "wal");
    assert!(temps_in(out.parent().unwrap()).is_empty());
}

#[test]
fn builds_are_deterministic_and_skip_when_up_to_date() {
    let f = Fixture::new(|_| {});
    let spec = spec_json(SPEC_CODES, "[]", None);
    let (a, b) = (f.out("a.db"), f.out("b.db"));
    f.build(&spec, &a, None, false).unwrap();
    f.build(&spec, &b, None, false).unwrap();
    let bytes = std::fs::read(&a).unwrap();
    assert_eq!(bytes, std::fs::read(&b).unwrap(), "byte-identical (DATA-06)");

    let mtime = std::fs::metadata(&a).unwrap().modified().unwrap();
    let rep = f.build(&spec, &a, None, false).unwrap();
    assert_eq!(rep.outcome, Outcome::UpToDate);
    assert_eq!(std::fs::metadata(&a).unwrap().modified().unwrap(), mtime);
    let rep = f.build(&spec, &a, None, true).unwrap();
    assert_eq!(rep.outcome, Outcome::Built);
    assert_eq!(std::fs::read(&a).unwrap(), bytes);
}

fn validation_errors(e: BuildError) -> String {
    match e {
        BuildError::Validation(list) => list.join("\n"),
        other => panic!("expected validation error, got {other}"),
    }
}

#[test]
fn a_missing_verse_fails_naming_the_book_and_keeps_the_old_db() {
    let good = Fixture::new(|_| {});
    let out = good.out("rhema.db");
    let spec = spec_json(SPEC_CODES, "[]", None);
    good.build(&spec, &out, None, false).unwrap();
    let before = std::fs::read(&out).unwrap();

    let bad = Fixture::new(|c| {
        c.execute("DELETE FROM verses WHERE translation_id = 3 AND book_number = 45 AND chapter = 2", []).unwrap();
    });
    let err = validation_errors(bad.build(&spec, &out, None, false).unwrap_err());
    assert!(err.contains("KJV: Romans has 15 verses, spec expects 16"), "{err}");
    assert!(err.contains("KJV: Romans has verses in 15 chapters"), "{err}");
    assert_eq!(std::fs::read(&out).unwrap(), before);
    assert!(temps_in(out.parent().unwrap()).is_empty());
}

#[test]
fn source_and_spec_must_match_exactly() {
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    let err = validation_errors(f.build(&spec_json(&[("KJV", "en"), ("AMP", "en")], "[]", None), &out, None, false).unwrap_err());
    assert!(err.contains("OYCB: in the source but not in the spec"), "{err}");
    let err = validation_errors(
        f.build(&spec_json(&[("KJV", "en"), ("AMP", "en"), ("OYCB", "yo"), ("NIV", "en")], "[]", None), &out, None, false)
            .unwrap_err(),
    );
    assert!(err.contains("NIV: in the spec but not in the source"), "{err}");
    let err = validation_errors(f.build(&spec_json(&[("KJV", "en"), ("AMP", "en"), ("OYCB", "ha")], "[]", None), &out, None, false).unwrap_err());
    assert!(err.contains("OYCB: language is \"yo\", spec says \"ha\""), "{err}");
    assert!(!out.exists());
}

#[test]
fn bad_rows_are_rejected() {
    let spec = spec_json(SPEC_CODES, "[]", None);
    let cases: [(&str, &str); 5] = [
        ("UPDATE verses SET text = '  ' WHERE translation_id = 1 AND book_number = 43 AND verse = 16", "AMP: verse 43.3.16 (John 3:16) has empty text"),
        ("UPDATE verses SET verse = 177 WHERE translation_id = 3 AND book_number = 43 AND verse = 16", "KJV: verse 43.3.177: verse number out of range"),
        ("UPDATE verses SET chapter = 22 WHERE translation_id = 3 AND book_number = 43 AND verse = 16", "KJV: verse 43.22.16: John has 21 chapters"),
        ("UPDATE verses SET verse = 1 WHERE translation_id = 3 AND book_number = 43 AND verse = 16", "KJV: verse 43.3.1 appears twice"),
        ("DELETE FROM books WHERE translation_id = 2 AND book_number = 66", "OYCB: has 65 books, expected 66"),
    ];
    for (sql, want) in cases {
        let f = Fixture::new(|c| {
            c.execute(sql, []).unwrap();
        });
        let err = validation_errors(f.build(&spec, &f.out("rhema.db"), None, false).unwrap_err());
        assert!(err.contains(want), "{sql}\n→ {err}");
    }
}

#[test]
fn listed_omission_placeholders_may_be_empty() {
    let f = Fixture::new(|c| {
        c.execute("UPDATE verses SET text = '' WHERE translation_id = 1 AND book_number = 43 AND verse = 16", []).unwrap();
    });
    let out = f.out("rhema.db");
    f.build(&spec_json(SPEC_CODES, r#"["43.3.16"]"#, None), &out, None, false).unwrap();
    let db = BibleDb::open(&out).unwrap();
    let amp = db.load_translation(&code("AMP")).unwrap();
    assert_eq!(amp.text(r(43, 3, 16)), None, "placeholder is never shown as text");
    assert_eq!(amp.chapter(43, 3).unwrap().last().map(|v| (v.verse, v.text.is_none())), Some((16, true)));
}

#[test]
fn text_is_nfc_normalised() {
    let f = Fixture::new(|c| {
        c.execute(
            "UPDATE verses SET text = ?1 WHERE translation_id = 2 AND book_number = 1 AND chapter = 1",
            ["Ní ìbe\u{0323}\u{0300}re\u{0323}\u{0300} O\u{0323}lo\u{0323}\u{0301}run"],
        )
        .unwrap();
    });
    let out = f.out("rhema.db");
    let rep = f.build(&spec_json(SPEC_CODES, "[]", None), &out, None, false).unwrap();
    assert_eq!(rep.normalized.iter().find(|(c, _)| c == "OYCB").unwrap().1, 1);
    let db = BibleDb::open(&out).unwrap();
    let text = db.load_translation(&code("OYCB")).unwrap().text(r(1, 1, 1)).unwrap();
    assert!(unicode_normalization::is_nfc(&text));
    let hits = db.search_typed("Olorun", &code("OYCB"), 5).unwrap();
    assert_eq!(hits.first().map(|h| h.verse.passage), Some(r(1, 1, 1)));
}

#[test]
fn cross_references_are_imported_with_ranges_and_pinned() {
    let f = Fixture::new(|_| {});
    let xf = f.dir.path().join("cross_references.txt");
    let text = "From Verse\tTo Verse\tVotes\t#test\nGen.1.1\tPs.96.5\t59\nGen.1.1\tJohn.1.1-John.1.3\t361\nGen.1.1\tRev.4.11\t-1\n";
    std::fs::write(&xf, text).unwrap();
    let out = f.out("rhema.db");
    let rep = f.build(&spec_json(SPEC_CODES, "[]", Some(&crate::sha256_hex(text.as_bytes()))), &out, Some(xf.clone()), false).unwrap();
    assert_eq!(rep.cross_references, 3);
    let db = BibleDb::open(&out).unwrap();
    assert_eq!(db.manifest().cross_references_sha256.as_deref(), Some(crate::sha256_hex(text.as_bytes()).as_str()));
    let x = db.cross_references(r(1, 1, 1)).unwrap();
    assert_eq!(x.len(), 2, "negative votes excluded at query time");
    assert_eq!((x[0].start(), x[0].end(), x[0].votes), (r(43, 1, 1), r(43, 1, 3), 361));

    // A changed file is rejected with both hashes.
    let err = f.build(&spec_json(SPEC_CODES, "[]", Some(&"0".repeat(64))), &f.out("other.db"), Some(xf), false).unwrap_err();
    assert!(matches!(&err, BuildError::HashMismatch { expected, .. } if expected == &"0".repeat(64)), "{err}");
    assert!(err.to_string().contains(&crate::sha256_hex(text.as_bytes())));
}

#[test]
fn stale_temp_files_are_removed() {
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(out.parent().unwrap().join(".rhema-build-1-dead.db"), b"partial").unwrap();
    f.build(&spec_json(SPEC_CODES, "[]", None), &out, None, false).unwrap();
    assert!(temps_in(out.parent().unwrap()).is_empty());
}

#[test]
fn a_non_empty_legacy_wal_is_refused() {
    let f = Fixture::new(|_| {});
    std::fs::write(format!("{}-wal", f.legacy.display()), b"pending pages").unwrap();
    let err = f.build(&spec_json(SPEC_CODES, "[]", None), &f.out("rhema.db"), None, false).unwrap_err();
    assert!(err.to_string().contains("non-empty -wal"), "{err}");
}

/// A source that delivers the same code twice (a future reader with two files for one code).
struct Twice(PathBuf);

impl crate::Source for Twice {
    fn kind(&self) -> crate::SourceKind {
        crate::SourceKind::LegacyDb
    }
    fn load(&self) -> Result<Vec<crate::SourceTranslation>, BuildError> {
        let mut all = LegacyDb::new(&self.0).load()?;
        let mut again = all.iter().find(|t| t.code == "KJV").cloned().expect("KJV in the fixture");
        for v in &mut again.verses {
            v.text = format!("other {}", v.text);
        }
        all.push(again);
        Ok(all)
    }
}

#[test]
fn a_code_delivered_twice_by_the_source_fails() {
    // DATA-01: nothing is skipped silently. The second KJV used to be dropped without a word,
    // and which of the two was built depended on the source's order.
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    let src = Twice(f.legacy.clone());
    let e = build(&BuildOptions { source: &src, spec_text: &spec_json(SPEC_CODES, "[]", None), cross_references: None, out: out.clone(), force: false })
        .unwrap_err();
    assert!(validation_errors(e).contains("KJV: delivered 2 times by the source"));
    assert!(!out.exists());
}

#[test]
fn the_finished_file_can_be_fsynced() {
    // Windows refuses FlushFileBuffers on a handle without write access, so syncing through a
    // read-only handle failed every build there (DATA-05, DATA-12). Only Windows can fail this.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.db");
    std::fs::write(&p, b"x").unwrap();
    crate::write::fsync_file(&p).unwrap();
}
