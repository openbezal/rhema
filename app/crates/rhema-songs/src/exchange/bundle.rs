//! `.rhemasongs`: a zip of versioned JSON and theme files (SONG-110).

use std::collections::HashSet;
use std::fs;
use std::io::{self, Cursor, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::{Incoming, IncomingSong, SkipReason, Skipped};
use crate::model::{ArrangementId, QuickText, Song, SongId};

const FORMAT: &str = "rhema.songs";
const VERSION: u32 = 1;
const DOCUMENT: &str = "songs.json";
const THEMES: &str = "themes/";
/// Unpacked limits: a small archive can unpack to anything.
const MAX_DOCUMENT: u64 = 128 * 1024 * 1024;
const MAX_ASSETS: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 2_000;
const MAX_SONGS: usize = 50_000;

/// A theme file that travels with the songs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    /// A plain file name such as `night.json`.
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleLibrary {
    pub name: String,
    #[serde(default)]
    pub code: Option<String>,
    pub songs: Vec<SongId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleEntry {
    Song {
        song: SongId,
        arrangement: ArrangementId,
        #[serde(default)]
        theme: Option<String>,
    },
    Text {
        #[serde(flatten)]
        text: QuickText,
        #[serde(default)]
        theme: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundlePlaylist {
    pub name: String,
    /// Name of the library it belongs to.
    #[serde(default)]
    pub library: Option<String>,
    pub entries: Vec<BundleEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Bundle {
    format: String,
    version: u32,
    pub songs: Vec<Song>,
    #[serde(default)]
    pub libraries: Vec<BundleLibrary>,
    #[serde(default)]
    pub playlists: Vec<BundlePlaylist>,
}

impl Bundle {
    pub fn new(
        songs: Vec<Song>,
        libraries: Vec<BundleLibrary>,
        playlists: Vec<BundlePlaylist>,
    ) -> Self {
        Self {
            format: FORMAT.into(),
            version: VERSION,
            songs,
            libraries,
            playlists,
        }
    }
}

/// A name that is safe as a file name on every platform. Anything else is refused, not repaired.
fn is_plain_name(name: &str) -> bool {
    let device = name
        .split('.')
        .next()
        .is_some_and(|s| matches!(s.to_uppercase().as_str(), "CON" | "PRN" | "AUX" | "NUL"));
    (1..=100).contains(&name.len())
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !device
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
}

/// Builds the archive bytes. The caller writes them with an atomic replace.
pub fn export_bundle(document: &[u8], assets: &[Asset]) -> Result<Vec<u8>, String> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    // No clock: the same library gives the same file.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    let mut put = |name: &str, bytes: &[u8]| -> Result<(), String> {
        z.start_file(name, options).map_err(|e| e.to_string())?;
        z.write_all(bytes).map_err(|e| e.to_string())
    };
    put(DOCUMENT, document)?;
    let mut seen = HashSet::new();
    for a in assets {
        if !is_plain_name(&a.name) || !seen.insert(a.name.to_lowercase()) {
            return Err(format!("theme file name not allowed: {}", a.name));
        }
        put(&format!("{THEMES}{}", a.name), &a.bytes)?;
    }
    z.finish()
        .map(Cursor::into_inner)
        .map_err(|e| e.to_string())
}

/// Writes a file so that a crash leaves either the old one or the new one, never half of one.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = Path::new(&temp);
    let made = (|| {
        let mut f = fs::File::create(temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        crate::store::rename(temp, path)
    })();
    if made.is_err() {
        let _ = fs::remove_file(temp);
    }
    made
}

/// Reads one member, never past `limit` whatever its header claims.
fn member(
    z: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, SkipReason> {
    let f = z
        .by_name(name)
        .map_err(|e| SkipReason::Unreadable(e.to_string()))?;
    if f.size() > limit {
        return Err(SkipReason::TooLarge);
    }
    let mut bytes = Vec::new();
    f.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| SkipReason::Unreadable(e.to_string()))?;
    if bytes.len() as u64 > limit {
        return Err(SkipReason::TooLarge);
    }
    Ok(bytes)
}

pub(super) fn read(bytes: &[u8], source: &str, out: &mut Incoming) -> Result<(), SkipReason> {
    let unreadable = |e: String| SkipReason::Unreadable(e);
    let mut z = ZipArchive::new(Cursor::new(bytes)).map_err(|e| unreadable(e.to_string()))?;
    if z.len() > MAX_ENTRIES {
        return Err(SkipReason::TooLarge);
    }
    let names: Vec<String> = z.file_names().map(str::to_owned).collect();
    if !names.iter().any(|n| n == DOCUMENT) {
        return Err(SkipReason::UnknownFormat);
    }
    let mut themes = Vec::new();
    for n in &names {
        match n.strip_prefix(THEMES) {
            Some("") => {}
            Some(t) if is_plain_name(t) => themes.push(t.to_owned()),
            _ if n == DOCUMENT => {}
            // One name reaching outside its folder is enough to distrust the whole archive.
            _ => return Err(unreadable(format!("it holds an unexpected file: {n:?}"))),
        }
    }
    let doc = member(&mut z, DOCUMENT, MAX_DOCUMENT)?;
    let bundle: Bundle = serde_json::from_slice(&doc).map_err(|e| unreadable(e.to_string()))?;
    if bundle.format != FORMAT {
        return Err(SkipReason::UnknownFormat);
    }
    if bundle.version > VERSION {
        return Err(unreadable("it was made by a newer Rhema".into()));
    }
    if bundle.songs.len() > MAX_SONGS {
        return Err(SkipReason::TooLarge);
    }
    let mut room = MAX_ASSETS;
    let mut assets = Vec::new();
    for name in themes {
        let bytes = member(&mut z, &format!("{THEMES}{name}"), room)?;
        room -= bytes.len() as u64;
        assets.push(Asset { name, bytes });
    }
    // Only now is anything handed over, so a bad archive adds nothing.
    let mut ids = HashSet::new();
    for song in bundle.songs {
        let checked = song.check().map_err(SkipReason::from).and_then(|()| {
            let twice = !ids.insert(song.id);
            if twice {
                Err(unreadable("two songs share an id".into()))
            } else {
                Ok(())
            }
        });
        match checked {
            Ok(()) => out.songs.push(IncomingSong {
                song,
                source: source.to_owned(),
                removed: Vec::new(),
                notes: Vec::new(),
            }),
            Err(reason) => out.skipped.push(Skipped {
                source: source.to_owned(),
                title: Some(song.title.chars().take(100).collect()),
                reason,
            }),
        }
    }
    out.libraries.extend(bundle.libraries);
    out.playlists.extend(bundle.playlists);
    out.assets.extend(assets);
    Ok(())
}
