//! Runs every replay under `tests/corpus` through the real actor and reducer (§5.1).

use std::path::Path;

#[test]
fn corpus_replays_pass() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let reports = rhema_detect::replay::run_dir(&dir).expect("corpus loads");
    assert!(reports.len() >= 6, "found {} cases", reports.len());
    let mut failed = Vec::new();
    for r in &reports {
        assert!(r.checks > 0, "{} checks nothing", r.name);
        if !r.passed() {
            failed.push(format!("{}:\n  {}", r.name, r.failures.join("\n  ")));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
