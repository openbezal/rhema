//! Makes the next version of the hymnals in a folder (docs/rewrite/11-hymn-library.md, HYM-05).
//!
//! `cargo run -p rhema-songs --example publish-hymnals -- FOLDER DATE [--check] "CODE=Name=/path" …`
//!
//! `--check` reads the books and reports on them without publishing. Nothing is sent anywhere.

use std::path::{Path, PathBuf};

use rhema_songs::exchange::{Book, Note, ReadOptions, load_paths, read_files};
use rhema_songs::hymnals::publish;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let check = args
        .iter()
        .position(|a| a == "--check")
        .map(|at| args.remove(at));
    let [folder, date, books @ ..] = args.as_slice() else {
        return Err("give a folder, a date and the books".into());
    };
    let mut all = Vec::new();
    for b in books {
        let mut parts = b.splitn(3, '=');
        let (Some(code), Some(name), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("not CODE=Name=/path: {b}").into());
        };
        let book = Some(Book {
            name: name.into(),
            code: code.into(),
        });
        let read = read_files(
            &load_paths(&[PathBuf::from(path)]),
            &ReadOptions {
                book,
                ..ReadOptions::default()
            },
        )?;
        println!(
            "{code}: {} hymns, {} left out, numbers missing: {:?}",
            read.songs.len(),
            read.skipped.len(),
            read.missing_numbers
        );
        let mut reasons = std::collections::BTreeMap::new();
        for s in &read.skipped {
            *reasons.entry(s.reason.to_string()).or_insert(0) += 1;
        }
        println!("  left out: {reasons:?}");
        for s in read.flagged() {
            let number = s.song.credits.hymn.as_ref().map_or("", |h| &h.number);
            for n in s
                .notes
                .iter()
                .filter(|n| !matches!(n, Note::RefrainMark(_)))
            {
                println!("  {number}: {n}");
            }
        }
        if read.songs.is_empty() {
            return Err(format!("{code} has no hymns").into());
        }
        all.push(read);
    }
    if check.is_none() {
        let n = publish(Path::new(folder), date, &all)?;
        println!(
            "Version {}: {} hymnals, {} hymns, {} bytes",
            n.version,
            n.books.len(),
            n.books.iter().map(|b| b.hymns).sum::<usize>(),
            n.bytes
        );
    }
    Ok(())
}
