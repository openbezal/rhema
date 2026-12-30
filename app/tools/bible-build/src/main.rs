//! `bible-build --from-legacy <rhema.db> --out <path> [--cross-references <cross_references.txt>]
//! [--spec <spec.json>] [--force]`

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use bible_build::legacy::LegacyDb;
use bible_build::spec::LEGACY_SPEC;
use bible_build::{BuildOptions, Outcome, build, input_summary};

const USAGE: &str = "\
usage: bible-build --from-legacy <path> --out <path> [options]

  --from-legacy <path>        v0.3.x data/rhema.db to convert (read only, opened immutable)
  --out <path>                output database; replaced atomically on success
  --cross-references <path>   openbible.info cross_references.txt (sha256 pinned by the spec)
  --spec <path>               source spec JSON (default: the bundled legacy-v0.3 spec)
  --force                     rebuild even when the output is up to date
";

struct Args {
    legacy: PathBuf,
    out: PathBuf,
    xrefs: Option<PathBuf>,
    spec: Option<PathBuf>,
    force: bool,
}

fn parse() -> Result<Args, String> {
    let mut legacy = None;
    let mut out = None;
    let mut xrefs = None;
    let mut spec = None;
    let mut force = false;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().map(PathBuf::from).ok_or_else(|| format!("{name} needs a value"));
        match a.to_str() {
            Some("--from-legacy") => legacy = Some(value("--from-legacy")?),
            Some("--out") => out = Some(value("--out")?),
            Some("--cross-references") => xrefs = Some(value("--cross-references")?),
            Some("--spec") => spec = Some(value("--spec")?),
            Some("--force") => force = true,
            Some("-h" | "--help") => return Err(String::new()),
            _ => return Err(format!("unknown argument {a:?}")),
        }
    }
    Ok(Args {
        legacy: legacy.ok_or("--from-legacy is required")?,
        out: out.ok_or("--out is required")?,
        xrefs,
        spec,
        force,
    })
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
        None => LEGACY_SPEC.to_owned(),
    };
    let start = Instant::now();
    let source = LegacyDb::new(&args.legacy);
    let opts = BuildOptions { source: &source, spec_text: &spec_text, cross_references: args.xrefs, out: args.out.clone(), force: args.force };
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
