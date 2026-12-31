//! `meaning-build [--bible <path>] [--model <dir>] [--out <path>]`, from the repository's root, after
//! `bible-build`. Takes a few minutes.

#![forbid(unsafe_code)]

mod pack;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use rhema_bible::BibleDb;
use rhema_core::{PassageRef, TranslationCode};
use rhema_meaning::{INDEX_FILE, Index, MODEL_FILE, Meaning, MeaningError, Model, Source, TRANSLATIONS};

const USAGE: &str = "\
usage: meaning-build [options]

Makes data/leaf.bin and data/bible-meaning.bin, which find verses by what they mean. Run it from the repository's
root, after bible-build, in release mode.

  --bible <path>   the Bible database (default: data/bible.sqlite3)
  --model <dir>    folder with the published model (default: models/leaf-ir)
  --out <path>     the index (default: bible-meaning.bin beside the Bible)
";

fn build(bible: &Path, model: &Path, out: &Path) -> Result<usize, MeaningError> {
    let db = BibleDb::open(bible)?;
    let mut verses: Vec<(PassageRef, String)> = Vec::new();
    let mut sources = Vec::new();
    let mut john = None;
    for code in TRANSLATIONS {
        let Some(t) = db.manifest().translations.iter().find(|t| t.code == code) else {
            return Err(MeaningError::OtherBible(code.into()));
        };
        sources.push(Source { code: code.into(), text_sha256: t.text_sha256.clone() });
        let translation = TranslationCode::new(code).map_err(|_| MeaningError::OtherBible(code.into()))?;
        let text = db.load_translation(&translation)?;
        for book in 1..=66 {
            for chapter in 1..=text.chapter_count(book) {
                for v in text.chapter(book, chapter).unwrap_or_default() {
                    if let Some(t) = v.text.filter(|t| !t.trim().is_empty()) {
                        verses.push((PassageRef { book, chapter, verse: v.verse }, t.to_string()));
                    }
                }
            }
        }
        john = john.or_else(|| text.text(PassageRef { book: 43, chapter: 3, verse: 16 }));
    }
    let model_file = model;
    let (model, fingerprint) = Model::load(model_file)?;
    // Long and short verses spread evenly over the threads.
    let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).max(1));
    let mut found: Vec<Vec<f32>> = vec![Vec::new(); verses.len()];
    std::thread::scope(|s| {
        let mut parts: Vec<Vec<(&str, &mut Vec<f32>)>> = (0..threads).map(|_| Vec::new()).collect();
        for (n, ((_, t), v)) in verses.iter().zip(&mut found).enumerate() {
            parts[n % threads].push((t, v));
        }
        for part in parts {
            s.spawn(|| part.into_iter().for_each(|(t, v)| *v = model.verse(t)));
        }
    });
    let mut index = Index::new(fingerprint, sources);
    for ((verse, _), v) in verses.iter().zip(&found) {
        index.push(*verse, v);
    }
    index.write(out)?;
    Meaning::open(model_file, out, db.manifest())?.check(john.as_deref().unwrap_or_default())?;
    Ok(index.len())
}

fn main() -> ExitCode {
    let (mut bible, mut model, mut out) = (PathBuf::from("data/bible.sqlite3"), PathBuf::from("models/leaf-ir"), None);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        let value = args.next().map(PathBuf::from);
        match (a.to_str(), value) {
            (Some("--bible"), Some(v)) => bible = v,
            (Some("--model"), Some(v)) => model = v,
            (Some("--out"), Some(v)) => out = Some(v),
            _ => {
                eprint!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let out = out.unwrap_or_else(|| bible.with_file_name(INDEX_FILE));
    let start = Instant::now();
    let packed = out.with_file_name(MODEL_FILE);
    match pack::pack(&model).and_then(|bytes| Ok(std::fs::write(&packed, bytes)?)) {
        Ok(()) => println!("{}", packed.display()),
        Err(e) => {
            eprintln!("meaning-build: {e}");
            return ExitCode::FAILURE;
        }
    }
    match build(&bible, &packed, &out) {
        Ok(n) => {
            println!("{}: {n} verses in {:.0} s", out.display(), start.elapsed().as_secs_f32());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("meaning-build: {e}");
            ExitCode::FAILURE
        }
    }
}
