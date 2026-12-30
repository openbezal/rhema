//! Replays transcripts through detection with a fake clock.
//!
//! `rhema-replay <dir>…` — each `<dir>` is a replay case (`meta.json`, `events.jsonl`,
//! `expect.jsonl`) or a directory of cases. Prints each case's expectation results and the
//! §5.4 metrics; exits non-zero if any expectation fails.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use rhema_detect::replay;

fn main() -> ExitCode {
    let dirs: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if dirs.is_empty()
        || dirs
            .iter()
            .any(|d| d.as_os_str() == "-h" || d.as_os_str() == "--help")
    {
        eprintln!("usage: rhema-replay <case-dir | corpus-dir>...");
        return ExitCode::from(2);
    }
    let (mut cases, mut failed) = (0, 0);
    for dir in &dirs {
        let reports = match replay::run_dir(dir) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        };
        for r in reports {
            cases += 1;
            let status = if r.passed() { "PASS" } else { "FAIL" };
            println!("{status} {} ({} checks)", r.name, r.checks);
            for f in &r.failures {
                println!("  ✗ {f}");
            }
            println!("{}", r.metrics);
            if !r.passed() {
                failed += 1;
            }
        }
    }
    println!("{} case(s), {} failed", cases, failed);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
