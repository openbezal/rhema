//! `meaning-build [--bible <path>] [--model <dir>] [--out <path>]`, from the repository's root, after
//! `bible-build`. Takes a few minutes.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use rhema_bible::BibleDb;
use rhema_core::{PassageRef, TranslationCode};
use rhema_meaning::{INDEX_FILE, Index, Meaning, MeaningError, Model, Source, TRANSLATIONS};

const USAGE: &str = "\
usage: meaning-build [options]

Makes data/bible-meaning.bin, which finds verses by what they mean. Run it from the repository's
root, after bible-build, in release mode.

  --bible <path>   the Bible database (default: data/bible.sqlite3)
  --model <dir>    folder with the sentence model (default: models/leaf-ir)
  --out <path>     the index (default: bible-meaning.bin beside the Bible)
";

/// Sentences given to the model at once.
const BATCH: usize = 32;

fn build(bible: &Path, model_dir: &Path, out: &Path) -> Result<usize, MeaningError> {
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
    let mut model = Model::load(model_dir)?;
    // Verses of about the same length together, so little of a batch is padding.
    verses.sort_by_key(|(r, t)| (t.len(), *r));
    let mut index = Index::new(Model::fingerprint(model_dir)?, sources);
    for (n, batch) in verses.chunks(BATCH).enumerate() {
        let texts: Vec<&str> = batch.iter().map(|(_, t)| t.as_str()).collect();
        for ((verse, _), v) in batch.iter().zip(model.verses(&texts)?) {
            index.push(*verse, &v);
        }
        if n % 500 == 0 {
            println!("  {} of {} verses", n * BATCH, verses.len());
        }
    }
    index.write(out)?;
    Meaning::open(model_dir, out, db.manifest())?.check(john.as_deref().unwrap_or_default())?;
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
    match build(&bible, &model, &out) {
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
