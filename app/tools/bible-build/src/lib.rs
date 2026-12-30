//! `bible-build`: builds the bundled Bible database (06-data §1.1, §4.3).
//!
//! Pipeline: a [`Source`] loads translations → each is validated against its spec entry
//! ([`validate`]) → the manifest is computed → if the existing output carries the same manifest
//! the build is skipped → otherwise the DB is written to a temp file, checked, closed, fsynced
//! and renamed over the output ([`write`]).
//!
//! v1 has one source, the legacy v0.3.x `data/rhema.db` ([`legacy::LegacyDb`]); the `Source`
//! trait is where `ebible_vpl` and `scrollmapper_json` readers plug in.

#![forbid(unsafe_code)]

pub mod legacy;
pub mod source;
pub mod spec;
pub mod validate;
pub mod write;
pub mod xref;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rhema_bible::schema::{MANIFEST_KEY, MANIFEST_VERSION, Manifest, ManifestTranslation, SCHEMA_SQL};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};

pub use source::{Source, SourceKind, SourceTranslation};
pub use spec::Spec;

/// `tool` field of the manifest.
pub const TOOL: &str = concat!("bible-build ", env!("CARGO_PKG_VERSION"));

#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("spec: {0}")]
    Spec(String),
    #[error("input: {0}")]
    Input(String),
    #[error("validation failed:\n  {}", .0.join("\n  "))]
    Validation(Vec<String>),
    #[error("cross_references line {line}: {msg}")]
    CrossReference { line: usize, msg: String },
    #[error("{file} changed: spec pins sha256 {expected}, file has {actual}")]
    HashMismatch { file: String, expected: String, actual: String },
    #[error("check failed: {0}")]
    Check(String),
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> Result<String, BuildError> {
    let mut f = std::fs::File::open(path).map_err(|e| BuildError::Input(format!("{}: {e}", path.display())))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// What to build.
pub struct BuildOptions<'a> {
    pub source: &'a dyn Source,
    /// Spec JSON text; its sha256 goes into the manifest.
    pub spec_text: &'a str,
    pub cross_references: Option<PathBuf>,
    pub out: PathBuf,
    /// Rebuild even when the output is up to date.
    pub force: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Built,
    UpToDate,
}

#[derive(Debug)]
pub struct BuildReport {
    pub outcome: Outcome,
    pub manifest: Manifest,
    /// Verses whose text NFC normalisation changed, per code.
    pub normalized: Vec<(String, usize)>,
    pub cross_references: usize,
    pub load: Duration,
    pub validate: Duration,
    pub write: Duration,
}

fn text_sha256(t: &validate::ValidTranslation) -> String {
    let mut h = Sha256::new();
    for (b, c, v, text) in &t.verses {
        h.update(format!("{b}\t{c}\t{v}\t{text}\n").as_bytes());
    }
    hex(&h.finalize())
}

/// The manifest stored in an existing output, if it is readable.
fn existing_manifest(out: &Path) -> Option<Manifest> {
    if !out.is_file() {
        return None;
    }
    let uri = rhema_bible::immutable_uri(out).ok()?;
    let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI).ok()?;
    let raw: String = conn
        .query_row("SELECT value FROM rhema_metadata WHERE key = ?1", [MANIFEST_KEY], |r| r.get(0))
        .optional()
        .ok()??;
    serde_json::from_str(&raw).ok()
}

pub fn build(opts: &BuildOptions<'_>) -> Result<BuildReport, BuildError> {
    let spec = Spec::parse(opts.spec_text)?;

    let t0 = Instant::now();
    let mut loaded = opts.source.load()?;
    let xref_input = match &opts.cross_references {
        Some(p) => {
            let bytes = std::fs::read(p).map_err(|e| BuildError::Input(format!("{}: {e}", p.display())))?;
            let actual = sha256_hex(&bytes);
            if let Some(pin) = &spec.cross_references
                && !pin.sha256.eq_ignore_ascii_case(&actual)
            {
                return Err(BuildError::HashMismatch { file: p.display().to_string(), expected: pin.sha256.clone(), actual });
            }
            let text = String::from_utf8(bytes).map_err(|_| BuildError::Input(format!("{}: not UTF-8", p.display())))?;
            Some((actual, text))
        }
        None => None,
    };
    let load = t0.elapsed();

    // DATA-01: a source translation without a spec, or a spec without its translation, fails.
    let t1 = Instant::now();
    let mut errors = Vec::new();
    for t in &loaded {
        if !spec.translations.iter().any(|s| s.code == t.code) {
            errors.push(format!("{}: in the source but not in the spec", t.code));
        }
    }
    for s in &spec.translations {
        let n = loaded.iter().filter(|t| t.code == s.code).count();
        if n > 1 {
            errors.push(format!("{}: delivered {n} times by the source", s.code));
        }
    }
    let mut valid = Vec::new();
    for s in &spec.translations {
        let Some(i) = loaded.iter().position(|t| t.code == s.code) else {
            errors.push(format!("{}: in the spec but not in the source", s.code));
            continue;
        };
        match validate::validate(s, loaded.swap_remove(i)) {
            Ok(v) => valid.push(v),
            Err(BuildError::Validation(list)) => errors.extend(list),
            Err(e) => return Err(e),
        }
    }
    if !errors.is_empty() {
        return Err(BuildError::Validation(errors));
    }
    let xrefs = match &xref_input {
        Some((_, text)) => {
            // Versification of what is being built: the last verse of each book's last chapter,
            // maximised over translations (as `chapter_max_verse`).
            let mut last: BTreeMap<u8, (u16, u16)> = BTreeMap::new();
            for t in &valid {
                for &(b, c, v, _) in &t.verses {
                    let e = last.entry(b).or_insert((c, v));
                    *e = (*e).max((c, v));
                }
            }
            xref::parse(text, &|b| last.get(&b).copied())?
        }
        None => Vec::new(),
    };
    let validate = t1.elapsed();

    let manifest = Manifest {
        version: MANIFEST_VERSION,
        tool: TOOL.to_owned(),
        schema_sha256: sha256_hex(SCHEMA_SQL.as_bytes()),
        spec_sha256: sha256_hex(opts.spec_text.as_bytes()),
        translations: valid
            .iter()
            .map(|t| ManifestTranslation {
                code: t.code.as_str().to_owned(),
                inputs: t.inputs.clone(),
                verses: u32::try_from(t.verses.len()).unwrap_or(u32::MAX),
                text_sha256: text_sha256(t),
            })
            .collect(),
        cross_references_sha256: xref_input.as_ref().map(|(h, _)| h.clone()),
    };
    let normalized = valid.iter().map(|t| (t.code.as_str().to_owned(), t.normalized)).collect();

    let t2 = Instant::now();
    let outcome = if !opts.force && existing_manifest(&opts.out).as_ref() == Some(&manifest) {
        Outcome::UpToDate
    } else {
        write::write_db(&opts.out, &valid, &xrefs, &manifest)?;
        Outcome::Built
    };
    Ok(BuildReport { outcome, manifest, normalized, cross_references: xrefs.len(), load, validate, write: t2.elapsed() })
}

/// Input names → hashes for every translation, for callers that want to print them.
pub fn input_summary(m: &Manifest) -> BTreeMap<String, String> {
    m.translations.iter().flat_map(|t| t.inputs.clone()).collect()
}

#[cfg(test)]
mod tests;
