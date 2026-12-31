//! One translation in one small file, as churches download it. The search index is not in it: the
//! app makes that itself ([`crate::write`]), which is most of a database's size.
//!
//! `RHBIBLE1`, then xz: one line of JSON about the translation, then a line per verse,
//! `book\tchapter\tverse\ttext`, in canonical order.

use std::io::{BufRead, BufReader, Read, Write};

use lzma_rust2::{XzOptions, XzReader, XzWriter};
use rhema_core::{TranslationCode, canon};
use serde::{Deserialize, Serialize};

use crate::write::{TranslationText, sha256_hex};

const MAGIC: &[u8] = b"RHBIBLE1";
/// The largest Bible is about 6 MB unpacked.
const MAX_UNPACKED: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
#[error("not a whole Bible pack: {0}")]
pub struct PackError(String);

fn bad(e: impl std::fmt::Display) -> PackError {
    PackError(e.to_string())
}

#[derive(Serialize, Deserialize)]
struct Head {
    code: String,
    title: String,
    native_title: Option<String>,
    language: String,
    license: String,
    public_domain: bool,
    books: Vec<(String, String)>,
    verses: usize,
    text_sha256: String,
}

pub fn pack(t: &TranslationText) -> Result<Vec<u8>, PackError> {
    let head = Head {
        code: t.code.as_str().to_owned(),
        title: t.title.clone(),
        native_title: t.native_title.clone(),
        language: t.language.clone(),
        license: t.license.clone(),
        public_domain: t.public_domain,
        books: t.books.clone(),
        verses: t.verses.len(),
        text_sha256: t.sha256(),
    };
    let write = || -> std::io::Result<Vec<u8>> {
        let mut w = XzWriter::new(MAGIC.to_vec(), XzOptions::with_preset(9))?;
        writeln!(w, "{}", serde_json::to_string(&head)?)?;
        for (b, c, v, text) in &t.verses {
            if text.contains('\n') {
                return Err(std::io::Error::other(format!("{b}.{c}.{v} has a line break")));
            }
            writeln!(w, "{b}\t{c}\t{v}\t{text}")?;
        }
        w.finish()
    };
    write().map_err(bad)
}

/// Refuses anything but exactly what [`pack`] was given.
pub fn unpack(bytes: &[u8]) -> Result<TranslationText, PackError> {
    let packed = bytes.strip_prefix(MAGIC).ok_or_else(|| bad("another kind of file"))?;
    let mut lines = BufReader::new(XzReader::new(packed, false).take(MAX_UNPACKED)).lines();
    let head = lines.next().ok_or_else(|| bad("it is empty"))?.map_err(bad)?;
    let head: Head = serde_json::from_str(&head).map_err(bad)?;
    let mut verses = Vec::with_capacity(head.verses.min(40_000));
    for line in lines {
        let line = line.map_err(bad)?;
        let mut parts = line.splitn(4, '\t');
        let mut read = || {
            let (b, c, v) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            Some((b, c, v, parts.next()?.to_owned()))
        };
        verses.push(read().ok_or_else(|| bad("a verse cannot be read"))?);
    }
    let t = TranslationText {
        code: TranslationCode::new(&head.code).map_err(|_| bad("its code"))?,
        title: head.title,
        native_title: head.native_title,
        language: head.language,
        license: head.license,
        public_domain: head.public_domain,
        books: head.books,
        verses,
        inputs: [("pack".to_owned(), sha256_hex(bytes))].into(),
    };
    if t.verses.len() != head.verses || t.sha256() != head.text_sha256 {
        return Err(bad("its text is not what was packed"));
    }
    if t.books.len() != canon::BOOKS.len() {
        return Err(bad("books are missing"));
    }
    Ok(t)
}

/// Any other file, made smaller for the way.
pub fn squeeze(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut w = XzWriter::new(Vec::new(), XzOptions::with_preset(9))?;
    w.write_all(bytes)?;
    w.finish()
}

/// What [`squeeze`] was given, or an error if that is more than `most` bytes.
pub fn unsqueeze(bytes: &[u8], most: u64) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    XzReader::new(bytes, false).take(most + 1).read_to_end(&mut out)?;
    if out.len() as u64 > most {
        return Err(std::io::Error::other("it is too big"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::{manifest, write_db};
    use crate::{BibleDb, Tier};

    pub(crate) fn small(code: &str, first: &str) -> TranslationText {
        TranslationText {
            code: TranslationCode::new(code).unwrap(),
            title: format!("{code} title"),
            native_title: None,
            language: "en".into(),
            license: "test".into(),
            public_domain: true,
            books: canon::BOOKS.iter().map(|b| (b.english.to_owned(), b.usfm.to_owned())).collect(),
            verses: vec![(1, 1, 1, first.into()), (43, 11, 35, "Jésus\twept.".into()), (66, 22, 21, String::new())],
            inputs: Default::default(),
        }
    }

    #[test]
    fn a_pack_comes_back_whole_and_a_damaged_one_is_refused() {
        let t = small("KJV", "In the beginning");
        let bytes = pack(&t).unwrap();
        let mut back = unpack(&bytes).unwrap();
        back.inputs.clear();
        assert_eq!(back, t);
        assert!(unpack(b"").is_err());
        assert!(unpack(&bytes[..bytes.len() - 20]).is_err());
        for at in (8..bytes.len()).step_by(7) {
            let mut b = bytes.clone();
            b[at] ^= 0x40;
            if let Ok(mut same) = unpack(&b) {
                same.inputs.clear();
                assert_eq!(same, t, "changed at {at}");
            }
        }
    }

    #[test]
    fn other_files_come_back_whole() {
        let file = b"hymn ".repeat(1000);
        let small = squeeze(&file).unwrap();
        assert!(small.len() < 200);
        assert_eq!(unsqueeze(&small, 5000).unwrap(), file);
        assert!(unsqueeze(&small, 4999).is_err());
    }

    #[test]
    fn packs_make_a_database_that_opens_and_searches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.sqlite3");
        let all = [small("KJV", "In the beginning God created"), small("NIV", "In the beginning God made")];
        write_db(&path, &all, &[], &manifest("test", String::new(), &all, None)).unwrap();
        let db = BibleDb::open(&path).unwrap();
        assert_eq!(db.catalog().translations.len(), 2);
        let niv = TranslationCode::new("NIV").unwrap();
        let hits = db.search_terms(Tier::All, &["made".into()], &[niv], 5).unwrap();
        assert_eq!(hits.len(), 1);
    }
}
