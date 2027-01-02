//! Builds from tiny Bibles written here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rhema_bible::BibleDb;
use rhema_core::{PassageRef, TranslationCode, canon};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::{BuildError, BuildOptions, Outcome, build};

type Files = BTreeMap<&'static str, Value>;

/// Every chapter has verse 1; John 3:16 is added with text of its own. The books of one file are in
/// reverse, so going by their position would show up.
fn files() -> Files {
    ["AMP", "OYCB", "KJV"]
        .into_iter()
        .map(|code| {
            let john = match code {
                "KJV" => "For God so loved the world, that he gave his only begotten Son",
                "AMP" => "For God so [greatly] loved and dearly prized the world",
                _ => "Nítorí Ọlọ́run fẹ́ aráyé tó bẹ́ẹ̀ gẹ́ẹ́",
            };
            let mut books: Vec<Value> = canon::BOOKS
                .iter()
                .map(|b| {
                    let mut chapters: Vec<Value> = (1..=b.chapters)
                        .map(|ch| json!({"chapter": ch, "verses": [{"verse": 1, "text": format!("{code} {} {ch}:1", b.english)}]}))
                        .collect();
                    if b.number == 43 {
                        chapters[2]["verses"].as_array_mut().unwrap().push(json!({"verse": 16, "text": john}));
                    }
                    json!({"name": b.english, "chapters": chapters})
                })
                .collect();
            if code == "AMP" {
                books.reverse();
            }
            (code, json!({"translation": code, "books": books}))
        })
        .collect()
}

/// John 3:16 in one of the files.
fn john_3_16<'a>(f: &'a mut Files, code: &str) -> &'a mut Value {
    let books = f.get_mut(code).unwrap()["books"].as_array_mut().unwrap();
    let john = books.iter_mut().find(|b| b["name"] == "John").unwrap();
    &mut john["chapters"][2]["verses"][1]
}

fn counts(extra_john: u32) -> Vec<u32> {
    canon::BOOKS.iter().map(|b| u32::from(b.chapters) + if b.number == 43 { extra_john } else { 0 }).collect()
}

const CODES: &[&str] = &["KJV", "AMP", "OYCB"];

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new(edit: impl FnOnce(&mut Files)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut all = files();
        edit(&mut all);
        for (code, v) in &all {
            std::fs::write(dir.path().join(format!("{code}.json")), v.to_string()).unwrap();
        }
        Self { dir }
    }
    /// A spec that fits this fixture's files.
    fn spec(&self, codes: &[&str], allowed_empty: &str, xref_pin: Option<&str>) -> String {
        let c = counts(1);
        let total: u32 = c.iter().sum();
        let ts: Vec<String> = codes
            .iter()
            .map(|code| {
                let sha = std::fs::read(self.dir.path().join(format!("{code}.json"))).map_or("none".into(), |b| crate::sha256_hex(&b));
                let (lang, pd) = (if *code == "OYCB" { "yo" } else { "en" }, *code == "KJV");
                format!(
                    r#"{{"code":"{code}","file":"{code}.json","sha256":"{sha}","title":"{code} Bible","license":"x","public_domain":{pd},"language":"{lang}","verses":{total},"book_verse_counts":{c:?},"allowed_empty":{allowed_empty}}}"#
                )
            })
            .collect();
        let xr = xref_pin.map_or(String::new(), |h| format!(r#","cross_references":{{"file":"x","source":"x","sha256":"{h}"}}"#));
        format!(r#"{{"version":2,"translations":[{}]{xr}}}"#, ts.join(","))
    }
    fn out(&self, name: &str) -> PathBuf {
        self.dir.path().join("out").join(name)
    }
    fn build(&self, spec: &str, out: &Path, xrefs: Option<PathBuf>, force: bool) -> Result<crate::BuildReport, BuildError> {
        build(&BuildOptions { packs: None, sources: self.dir.path().to_owned(), spec_text: spec, cross_references: xrefs, out: out.to_owned(), force })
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
fn books_are_told_by_name_never_by_place() {
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    let rep = f.build(&f.spec(CODES, "[]", None), &out, None, false).unwrap();
    assert_eq!(rep.outcome, Outcome::Built);
    let db = BibleDb::open(&out).unwrap();
    // Sort order comes from the spec, not from the files.
    let order: Vec<_> = db.catalog().translations.iter().map(|t| t.code.as_str().to_owned()).collect();
    assert_eq!(order, ["KJV", "AMP", "OYCB"]);
    let kjv = db.load_translation(&code("KJV")).unwrap();
    let amp = db.load_translation(&code("AMP")).unwrap();
    assert!(kjv.text(r(43, 3, 16)).unwrap().contains("only begotten Son"));
    assert!(amp.text(r(43, 3, 16)).unwrap().contains("[greatly]"));
    assert_eq!(kjv.text(r(1, 1, 1)).as_deref(), Some("KJV Genesis 1:1"));
    let yo = db.load_translation(&code("OYCB")).unwrap();
    assert_eq!(yo.book_name(43), Some("John"));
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
    let spec = f.spec(CODES, "[]", None);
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
    let spec = good.spec(CODES, "[]", None);
    good.build(&spec, &out, None, false).unwrap();
    let before = std::fs::read(&out).unwrap();

    let bad = Fixture::new(|f| {
        let romans = &mut f.get_mut("KJV").unwrap()["books"][44];
        assert_eq!(romans["name"], "Romans");
        romans["chapters"].as_array_mut().unwrap().remove(1);
    });
    // A file that is not the pinned one is refused before it is even read.
    let e = bad.build(&spec, &out, None, false).unwrap_err();
    assert!(matches!(e, BuildError::HashMismatch { .. }), "{e}");
    let spec = bad.spec(CODES, "[]", None);
    let err = validation_errors(bad.build(&spec, &out, None, false).unwrap_err());
    assert!(err.contains("KJV: Romans has 15 verses, spec expects 16"), "{err}");
    assert!(err.contains("KJV: Romans has verses in 15 chapters"), "{err}");
    assert_eq!(std::fs::read(&out).unwrap(), before);
    assert!(temps_in(out.parent().unwrap()).is_empty());
}

#[test]
fn a_listed_bible_without_its_file_fails() {
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    let err = f.build(&f.spec(&["KJV", "NIV"], "[]", None), &out, None, false).unwrap_err().to_string();
    assert!(err.contains("NIV: ") && err.contains("NIV.json"), "{err}");
    assert!(!out.exists());
}

#[test]
fn bad_rows_are_rejected() {
    type Edit = fn(&mut Files);
    let cases: [(Edit, &str); 6] = [
        (|f| john_3_16(f, "AMP")["text"] = json!("  "), "AMP: verse 43.3.16 (John 3:16) has empty text"),
        (|f| john_3_16(f, "KJV")["verse"] = json!(177), "KJV: verse 43.3.177: verse number out of range"),
        (|f| f.get_mut("KJV").unwrap()["books"][42]["chapters"][2]["chapter"] = json!(22), "KJV: verse 43.22.16: John has 21 chapters"),
        (|f| john_3_16(f, "KJV")["verse"] = json!(1), "KJV: verse 43.3.1 appears twice"),
        (|f| drop(f.get_mut("OYCB").unwrap()["books"].as_array_mut().unwrap().pop()), "OYCB: has 65 books, expected 66"),
        (|f| f.get_mut("OYCB").unwrap()["books"][0]["name"] = json!("Exodus"), "OYCB: book 2 is listed twice"),
    ];
    for (edit, want) in cases {
        let f = Fixture::new(edit);
        let err = validation_errors(f.build(&f.spec(CODES, "[]", None), &f.out("rhema.db"), None, false).unwrap_err());
        assert!(err.contains(want), "{want}\n→ {err}");
    }
    let f = Fixture::new(|f| f.get_mut("KJV").unwrap()["books"][0]["name"] = json!("Tobit"));
    let err = f.build(&f.spec(CODES, "[]", None), &f.out("rhema.db"), None, false).unwrap_err().to_string();
    assert!(err.contains("unknown book \"Tobit\""), "{err}");
}

#[test]
fn listed_omission_placeholders_may_be_empty() {
    let f = Fixture::new(|f| john_3_16(f, "AMP")["text"] = json!(""));
    let out = f.out("rhema.db");
    f.build(&f.spec(CODES, r#"["43.3.16"]"#, None), &out, None, false).unwrap();
    let db = BibleDb::open(&out).unwrap();
    let amp = db.load_translation(&code("AMP")).unwrap();
    assert_eq!(amp.text(r(43, 3, 16)), None, "placeholder is never shown as text");
    assert_eq!(amp.chapter(43, 3).unwrap().last().map(|v| (v.verse, v.text.is_none())), Some((16, true)));
}

#[test]
fn text_is_nfc_normalised() {
    let f = Fixture::new(|f| {
        f.get_mut("OYCB").unwrap()["books"][0]["chapters"][0]["verses"][0]["text"] =
            json!("Ní ìbe\u{0323}\u{0300}re\u{0323}\u{0300} O\u{0323}lo\u{0323}\u{0301}run");
    });
    let out = f.out("rhema.db");
    let rep = f.build(&f.spec(CODES, "[]", None), &out, None, false).unwrap();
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
    let rep = f.build(&f.spec(CODES, "[]", Some(&crate::sha256_hex(text.as_bytes()))), &out, Some(xf.clone()), false).unwrap();
    assert_eq!(rep.cross_references, 3);
    let db = BibleDb::open(&out).unwrap();
    assert_eq!(db.manifest().cross_references_sha256.as_deref(), Some(crate::sha256_hex(text.as_bytes()).as_str()));
    let x = db.cross_references(r(1, 1, 1)).unwrap();
    assert_eq!(x.len(), 2, "negative votes excluded at query time");
    assert_eq!((x[0].start(), x[0].end(), x[0].votes), (r(43, 1, 1), r(43, 1, 3), 361));

    // A changed file is rejected with both hashes.
    let err = f.build(&f.spec(CODES, "[]", Some(&"0".repeat(64))), &f.out("other.db"), Some(xf), false).unwrap_err();
    assert!(matches!(&err, BuildError::HashMismatch { expected, .. } if expected == &"0".repeat(64)), "{err}");
    assert!(err.to_string().contains(&crate::sha256_hex(text.as_bytes())));
}

#[test]
fn stale_temp_files_are_removed() {
    let f = Fixture::new(|_| {});
    let out = f.out("rhema.db");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(out.parent().unwrap().join(".rhema-build-1-dead.db"), b"partial").unwrap();
    f.build(&f.spec(CODES, "[]", None), &out, None, false).unwrap();
    assert!(temps_in(out.parent().unwrap()).is_empty());
}

#[test]
fn the_finished_file_can_be_fsynced() {
    // Windows refuses FlushFileBuffers on a handle without write access, so syncing through a
    // read-only handle failed every build there (DATA-05, DATA-12). Only Windows can fail this.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.db");
    std::fs::write(&p, b"x").unwrap();
    rhema_bible::write::fsync_file(&p).unwrap();
}
