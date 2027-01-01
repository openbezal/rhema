//! `library-publish --out <folder> --packs <dir> [--meaning <dir>] [--hymnals <folder>] [--singers <file>]`
//!
//! Makes the next version of the library in a folder on this computer. Nothing is uploaded: copy the
//! folder to the bucket afterwards, `latest.json` last.

#![forbid(unsafe_code)]

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rhema_library::{Item, Kind, publish};
use rhema_songs::{hymnals, singers};

const USAGE: &str = "\
usage: library-publish --out <folder> --packs <dir> [--meaning <dir>] [--hymnals <folder>] [--singers <file>]

  --out <folder>      the library; a new version is added to it
  --packs <dir>       the Bibles, from `bible-build --packs`
  --meaning <dir>     folder with leaf.bin and bible-meaning.bin, from `meaning-build`
  --hymnals <folder>  published hymnals: only books we may share
  --singers <file>    the list of singers, singers.txt: names, titles and page addresses
";

/// The order the Bibles are listed in, in Rhema. Others follow by name.
const ORDER: [&str; 12] = ["KJV", "NKJV", "NIV", "NLT", "ESV", "NASB", "AMP", "OYCB", "BSRK", "BIUO", "SPARV", "PORBLIVRE"];

fn read(p: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn run(out: &Path, packs: &Path, meaning: Option<&Path>, songs: Option<&Path>, list: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let mut items = Vec::new();
    let mut found: Vec<PathBuf> = std::fs::read_dir(packs)?.flatten().map(|f| f.path()).collect();
    found.retain(|p| p.extension().is_some_and(|e| e == "rhbible"));
    let code = |p: &PathBuf| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    found.sort_by_key(|p| (ORDER.iter().position(|o| *o == code(p)).unwrap_or(ORDER.len()), code(p)));
    for p in &found {
        let name = code(p);
        items.push(Item { kind: Kind::Bible, file: format!("bible-{name}.rhbible"), name, bytes: read(p)? });
    }
    if let Some(dir) = meaning {
        for (kind, file) in [(Kind::Model, "leaf.bin"), (Kind::Index, "bible-meaning.bin")] {
            items.push(Item { kind, name: file.into(), file: file.into(), bytes: read(&dir.join(file))? });
        }
    }
    let mut about = None;
    if let Some(dir) = songs {
        let n = hymnals::latest(dir)?;
        let bytes = rhema_bible::pack::squeeze(&read(&dir.join(&n.file))?)?;
        items.push(Item { kind: Kind::Hymnals, name: n.file.clone(), file: format!("{}.xz", n.file), bytes });
        about = Some(serde_json::to_value(&n)?);
    }
    if let Some(file) = list {
        let bytes = read(file)?;
        if !std::str::from_utf8(&bytes).is_ok_and(singers::is_list) {
            return Err(format!("{}: not a list of singers", file.display()).into());
        }
        items.push(Item { kind: Kind::Singers, name: "singers.txt".into(), file: "singers.xz".into(), bytes: rhema_bible::pack::squeeze(&bytes)? });
    }
    let today = time::OffsetDateTime::now_utc().date();
    let date = format!("{}-{:02}-{:02}", today.year(), u8::from(today.month()), today.day());
    let n = publish(out, &date, &items, about)?;
    for f in n.all() {
        println!("  {:>10}  {}", f.bytes, f.file);
    }
    println!("version {} in {}: {:.1} MB", n.version, out.display(), n.all().map(|f| f.bytes).sum::<u64>() as f64 / 1e6);
    Ok(())
}

fn main() -> ExitCode {
    let (mut out, mut packs, mut meaning, mut songs, mut list) = (None, None, None, None, None);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        let value = args.next().map(PathBuf::from);
        match a.to_str() {
            Some("--out") if value.is_some() => out = value,
            Some("--packs") if value.is_some() => packs = value,
            Some("--meaning") if value.is_some() => meaning = value,
            Some("--hymnals") if value.is_some() => songs = value,
            Some("--singers") if value.is_some() => list = value,
            _ => {
                eprint!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(out), Some(packs)) = (out, packs) else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(&out, &packs, meaning.as_deref(), songs.as_deref(), list.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("library-publish: {e}");
            ExitCode::FAILURE
        }
    }
}
