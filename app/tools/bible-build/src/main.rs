//! `bible-build [--sources <dir>] [--out <path>] [--cross-references <path>] [--spec <path>]
//! [--force]`, from the repository's root.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use bible_build::spec::BUNDLED;
use bible_build::{BuildOptions, Outcome, build, input_summary};

const USAGE: &str = "\
usage: bible-build [options]

Makes data/bible.sqlite3 from the Bibles in data/sources. Run it from the repository's root.

  --sources <dir>             folder with the Bible files (default: data/sources)
  --out <path>                output database; replaced atomically on success (default: data/bible.sqlite3)
  --cross-references <path>   openbible.info file (default: data/cross-refs/cross_references.txt)
  --spec <path>               which Bibles, and what each must hold (default: the bundled one)
  --packs <dir>               also write each Bible as the small file churches download
  --force                     rebuild even when the output is up to date
";

struct Args {
    sources: PathBuf,
    out: PathBuf,
    xrefs: PathBuf,
    spec: Option<PathBuf>,
    packs: Option<PathBuf>,
    force: bool,
}

fn parse() -> Result<Args, String> {
    let mut args = Args {
        sources: "data/sources".into(),
        out: "data/bible.sqlite3".into(),
        xrefs: "data/cross-refs/cross_references.txt".into(),
        spec: None,
        packs: None,
        force: false,
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().map(PathBuf::from).ok_or_else(|| format!("{name} needs a value"));
        match a.to_str() {
            Some("--sources") => args.sources = value("--sources")?,
            Some("--out") => args.out = value("--out")?,
            Some("--cross-references") => args.xrefs = value("--cross-references")?,
            Some("--spec") => args.spec = Some(value("--spec")?),
            Some("--packs") => args.packs = Some(value("--packs")?),
            Some("--force") => args.force = true,
            Some("-h" | "--help") => return Err(String::new()),
            _ => return Err(format!("unknown argument {a:?}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    let args = match parse() {
        Ok(a) => a,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("bible-build: {msg}\n");
            }
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let spec_text = match &args.spec {
        Some(p) => match std::fs::read_to_string(p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("bible-build: {}: {e}", p.display());
                return ExitCode::FAILURE;
            }
        },
        None => BUNDLED.to_owned(),
    };
    let start = Instant::now();
    let opts = BuildOptions { sources: args.sources, spec_text: &spec_text, cross_references: Some(args.xrefs), out: args.out.clone(), packs: args.packs, force: args.force };
    match build(&opts) {
        Ok(r) => {
            for t in &r.manifest.translations {
                let n = r.normalized.iter().find(|(c, _)| c == &t.code).map_or(0, |(_, n)| *n);
                println!("  {:<6} {:>6} verses  text {}  ({} NFC-normalised)", t.code, t.verses, &t.text_sha256[..12], n);
            }
            for (name, hash) in input_summary(&r.manifest) {
                println!("  input  {name}  {hash}");
            }
            println!("  cross references: {}", r.cross_references);
            println!(
                "  load {:.2}s  validate {:.2}s  write {:.2}s  total {:.2}s",
                r.load.as_secs_f64(),
                r.validate.as_secs_f64(),
                r.write.as_secs_f64(),
                start.elapsed().as_secs_f64()
            );
            match r.outcome {
                Outcome::Built => println!("built {}", args.out.display()),
                Outcome::UpToDate => println!("up to date: {}", args.out.display()),
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("bible-build: {e}");
            eprintln!("bible-build: {} was left untouched", args.out.display());
            ExitCode::FAILURE
        }
    }
}
