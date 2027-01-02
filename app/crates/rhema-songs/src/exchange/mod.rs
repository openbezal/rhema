//! Reading songs from files (SONG-107 – SONG-110, SONG-127 – SONG-133). Nothing here touches the
//! library: a read gives [`Incoming`] songs with everything the import dialog must show, and
//! `SongStore::import` saves them.
//!
//! Every file is treated as hostile: sizes are capped before parsing, no file name from an archive
//! is ever used as a path, XML may not declare entities, and a bad file is a reason, not a panic.

mod book;
mod book_json;
mod book_text;
mod bundle;
mod foreign;
mod openlyrics;
#[cfg(test)]
mod tests;
mod text;

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub(crate) use bundle::Bundle;
pub use bundle::{Asset, BundleEntry, BundleLibrary, BundlePlaylist, export_bundle, write_file};

use foreign::{easyworship, openlp, propresenter, song_list, videopsalm};

use crate::model::{Rights, Song, SongError};
use crate::parse::{DEFAULT_LINES_PER_SLIDE, Removed};

/// Largest single text, XML or JSON file, and largest song archive.
pub const MAX_TEXT: usize = 1024 * 1024;
pub const MAX_XML: usize = 2 * 1024 * 1024;
pub const MAX_JSON: usize = 8 * 1024 * 1024;
pub const MAX_BUNDLE: usize = 64 * 1024 * 1024;
/// Most files read from one folder or drop.
pub const MAX_FILES: usize = 5_000;
/// A hymn part longer than this is probably several verses run together.
pub const LONG_PART_LINES: usize = 10;

/// A file already read into memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    /// File name only, for messages and for a hymn's number or a song's title.
    pub name: String,
    pub bytes: Vec<u8>,
}

/// What a file turned out to be, judged by its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// A `.rhemasongs` archive.
    Bundle,
    OpenLyrics,
    /// `{"hymns": {"1": {…}}, "categories": {…}}`
    HymnMapJson,
    /// `{"hymns": [{"number": "1", "lyrics": […]}]}`
    HymnListJson,
    /// `[{"number": 1, "lyrics": […]}]` or `[{"id": 1, "verses": [[…]], "chorus": […]}]`
    HymnArrayJson,
    /// `001 – Title`, then blocks headed by a verse number or "Refrain".
    NumberedHymn,
    /// `Title:`, `Author:`, `Hymnal:` … then `[Verse 1]` blocks.
    LabelledHymn,
    /// One song's words.
    PlainText,
    /// `[{"title": "…", "sections": [{"label": "Verse 1", "lyrics": "…"}]}]`
    SongListJson,
    EasyWorship,
    ProPresenter,
    VideoPsalm,
    OpenLp,
}

impl Format {
    /// These need a book name and code from the operator.
    pub fn is_hymn_book(self) -> bool {
        matches!(
            self,
            Self::HymnMapJson
                | Self::HymnListJson
                | Self::HymnArrayJson
                | Self::NumberedHymn
                | Self::LabelledHymn
        )
    }
}

/// A hymn book: "Gospel Hymns and Songs", "GHS".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pub name: String,
    pub code: String,
}

#[derive(Clone, Debug)]
pub struct ReadOptions {
    pub lines_per_slide: u8,
    /// Files that are hymns become numbers of this book.
    pub book: Option<Book>,
    /// Also take hymns marked "not permitted" (left out by default).
    pub include_not_permitted: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            lines_per_slide: DEFAULT_LINES_PER_SLIDE,
            book: None,
            include_not_permitted: false,
        }
    }
}

/// A likely loss or an oddity the operator should look at.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Note {
    #[error("Verse numbers jump from {after} to {next}")]
    VerseNumbersSkip { after: u32, next: u32 },
    #[error("Two verses are numbered {number}; the second is now {renamed}")]
    VerseNumberTwice { number: u32, renamed: u32 },
    #[error("{0} has no words and was left out")]
    EmptyPart(String),
    #[error("A refrain mark inside {0} was removed")]
    RefrainMark(String),
    #[error("{name} is {lines} lines long")]
    LongPart { name: String, lines: usize },
    #[error("The order in the file does not fit its parts, so the usual order is used")]
    OrderIgnored,
    #[error("Unknown rights wording: {0}")]
    UnknownRights(String),
    #[error("Its hymn number is already used, so the copy has none")]
    NumberDropped,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SkipReason {
    #[error("The file can't be read: {0}")]
    Unreadable(String),
    #[error("The file is too big")]
    TooLarge,
    #[error("Too many files at once ({MAX_FILES} is the most)")]
    TooManyFiles,
    #[error("Not a song file Rhema knows")]
    UnknownFormat,
    #[error("Not a hymn: it has no number")]
    NoNumber,
    #[error("It has no words")]
    NoWords,
    #[error(transparent)]
    OverLimit(#[from] SongError),
    #[error("Marked as not permitted for projection")]
    NotPermitted,
    #[error("Number {0} is already in this file or folder")]
    SameNumber(String),
    #[error("Left out by you")]
    Chosen,
    #[error("Choose SongWords.db with it: EasyWorship keeps the words there")]
    NeedsSongWords,
    #[error("Choose Songs.db with it: EasyWorship keeps the titles there")]
    NeedsSongs,
    #[error("A song like it is already in your library")]
    NeedsAnswer,
    #[error("{0}")]
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// The file it came from.
    pub source: String,
    /// Song title or hymn number, when known.
    pub title: Option<String>,
    pub reason: SkipReason,
}

/// One song ready to be saved, with what the dialog lists beside it (SONG-108).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingSong {
    pub song: Song,
    pub source: String,
    pub removed: Vec<Removed>,
    pub notes: Vec<Note>,
}

impl IncomingSong {
    pub fn slide_count(&self) -> usize {
        self.song.slide_count()
    }

    pub fn rights(&self) -> Rights {
        self.song.credits.rights
    }
}

/// Everything found in the chosen files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Incoming {
    pub songs: Vec<IncomingSong>,
    pub skipped: Vec<Skipped>,
    pub book: Option<Book>,
    /// Ranges of hymn numbers missing between the first and the last, inclusive.
    pub missing_numbers: Vec<(u32, u32)>,
    pub libraries: Vec<BundleLibrary>,
    pub playlists: Vec<BundlePlaylist>,
    /// Theme files from an archive. Names are plain file names, checked.
    pub assets: Vec<Asset>,
}

impl Incoming {
    /// Songs with at least one note, for "Look at these".
    pub fn flagged(&self) -> impl Iterator<Item = &IncomingSong> {
        self.songs.iter().filter(|s| !s.notes.is_empty())
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The dialog asks for a book name and code, then reads again.
    #[error("These are hymns. Give the book a name and a short code first.")]
    NeedsBook(Format),
}

/// Files read from disk, and the ones that could not be.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub files: Vec<SourceFile>,
    pub skipped: Vec<Skipped>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The databases other programs keep a few folders down. EasyWorship's come as a pair.
const DATABASES: [&str; 3] = ["Songs.db", "SongWords.db", "songs.sqlite"];

/// ProPresenter keeps one file for each song, in folders of the operator's own.
const DOCUMENTS: [&str; 4] = ["pro", "pro4", "pro5", "pro6"];

fn from_another_program(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default();
    DATABASES.iter().any(|d| name.eq_ignore_ascii_case(d))
        || path
            .extension()
            .is_some_and(|e| DOCUMENTS.iter().any(|d| e.eq_ignore_ascii_case(d)))
}

/// Song files of other programs in the folders under `folder`, so that picking the program's own
/// folder is enough. Links are not followed.
fn programs_under(folder: &Path, deeper: usize, seen: &mut usize, out: &mut Vec<PathBuf>) {
    let Ok(inside) = fs::read_dir(folder) else {
        return;
    };
    let mut folders = Vec::new();
    for e in inside.flatten() {
        *seen += 1;
        if *seen > 20_000 {
            return;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push(e.path()),
            Ok(t) if t.is_file() => {
                let path = e.path();
                if from_another_program(&path) {
                    out.push(path);
                }
            }
            _ => {}
        }
    }
    if deeper > 0 {
        folders.sort();
        for f in folders {
            programs_under(&f, deeper - 1, seen, out);
        }
    }
}

/// What a program that is still open has written beside its database.
fn unsaved_changes(database: &Path, limit: usize) -> Option<Vec<u8>> {
    let mut beside = database.as_os_str().to_owned();
    beside.push("-wal");
    let beside = Path::new(&beside);
    let size = fs::metadata(beside)
        .ok()
        .filter(fs::Metadata::is_file)?
        .len();
    if size == 0 || size > limit as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(beside)
        .ok()?
        .take(limit as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// The other half of EasyWorship's pair, beside the one picked.
fn other_half(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?;
    let [songs, words, _] = DATABASES;
    let other = if name.eq_ignore_ascii_case(songs) {
        words
    } else if name.eq_ignore_ascii_case(words) {
        songs
    } else {
        return None;
    };
    let inside = fs::read_dir(path.parent()?).ok()?;
    inside
        .flatten()
        .find(|e| e.file_name().eq_ignore_ascii_case(other))
        .map(|e| e.path())
}

/// Reads picked files and the files directly inside picked folders, in name order. Hidden files
/// are ignored, and song files of other programs are looked for deeper down.
/// Sizes are capped while reading, so a growing or endless file cannot fill memory.
pub fn load_paths(paths: &[PathBuf]) -> Sources {
    let mut out = Sources::default();
    let mut list: Vec<PathBuf> = Vec::new();
    for p in paths {
        if !p.is_dir() {
            list.push(p.clone());
            list.extend(other_half(p).filter(|o| !paths.contains(o)));
            continue;
        }
        let inside = fs::read_dir(p).and_then(|d| {
            d.map(|e| e.map(|e| e.path()))
                .collect::<io::Result<Vec<PathBuf>>>()
        });
        match inside {
            Ok(mut inside) => {
                inside.retain(|f| f.is_file() && !file_name(f).starts_with('.'));
                inside.sort();
                let mut deep = Vec::new();
                programs_under(p, 6, &mut 0, &mut deep);
                deep.retain(|d| !inside.contains(d));
                list.extend(inside);
                list.extend(deep);
            }
            Err(e) => out.skipped.push(Skipped {
                source: file_name(p),
                title: None,
                reason: SkipReason::Unreadable(e.to_string()),
            }),
        }
    }
    let mut room = 2 * MAX_BUNDLE;
    for (i, path) in list.iter().enumerate() {
        let name = file_name(path);
        let read = || -> Result<Vec<u8>, SkipReason> {
            if i >= MAX_FILES {
                return Err(SkipReason::TooManyFiles);
            }
            let bad = |e: io::Error| SkipReason::Unreadable(e.to_string());
            if !fs::metadata(path).map_err(bad)?.is_file() {
                return Err(SkipReason::Unreadable("not a regular file".into()));
            }
            let cap = MAX_BUNDLE.min(room);
            let mut bytes = Vec::new();
            fs::File::open(path)
                .map_err(bad)?
                .take(cap as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(bad)?;
            if bytes.len() > cap {
                return Err(SkipReason::TooLarge);
            }
            if foreign::is_sqlite(&bytes)
                && let Some(changes) = unsaved_changes(path, cap)
                && let Some(newer) = foreign::with_changes(&bytes, &changes)
                && newer.len() <= cap
            {
                bytes = newer;
            }
            Ok(bytes)
        };
        match read() {
            Ok(bytes) => {
                room -= bytes.len();
                out.files.push(SourceFile { name, bytes });
            }
            Err(reason) => out.skipped.push(Skipped {
                source: name,
                title: None,
                reason,
            }),
        }
    }
    out
}

/// A file after its format is known and its text decoded.
enum Opened {
    Bundle,
    Zip(Format, Vec<String>),
    Database(Database, foreign::Database),
    /// Not text, not a zip and not a database.
    Binary(Format),
    Xml(String),
    ProPresenter(String),
    VideoPsalm(String),
    Json(Format, serde_json::Value),
    Text(Format, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Database {
    EasyWorshipSongs,
    EasyWorshipWords,
    OpenLp,
}

fn open(f: &SourceFile) -> Result<Opened, SkipReason> {
    if f.bytes.starts_with(b"PK\x03\x04") {
        return if f.bytes.len() > MAX_BUNDLE {
            Err(SkipReason::TooLarge)
        } else {
            let names = foreign::zip_names(&f.bytes).unwrap_or_default();
            Ok(if easyworship::is_schedule_zip(&names) {
                Opened::Zip(Format::EasyWorship, names)
            } else if propresenter::is_zip(&names) {
                Opened::Zip(Format::ProPresenter, names)
            } else if videopsalm::is_zip(&names) {
                Opened::Zip(Format::VideoPsalm, names)
            } else {
                Opened::Bundle
            })
        };
    }
    if foreign::is_sqlite(&f.bytes) {
        let db = foreign::open_database(&f.bytes)?;
        let kind = if openlp::is_songs(&db) {
            Database::OpenLp
        } else if easyworship::is_songs(&db) {
            Database::EasyWorshipSongs
        } else if easyworship::is_words(&db) {
            Database::EasyWorshipWords
        } else {
            return Err(SkipReason::UnknownFormat);
        };
        return Ok(Opened::Database(kind, db));
    }
    if easyworship::is_old_schedule(&f.bytes) {
        return Ok(Opened::Binary(Format::EasyWorship));
    }
    if propresenter::is_seven(&f.bytes) {
        return Ok(Opened::Binary(Format::ProPresenter));
    }
    if f.bytes.len() > MAX_JSON {
        return Err(SkipReason::TooLarge);
    }
    let s = text::decode(&f.bytes)?;
    let start = s.trim_start();
    if start.starts_with('<') {
        // Its slides carry fonts, positions and pictures, so it has the larger limit.
        return if propresenter::is_xml(start) {
            Ok(Opened::ProPresenter(s))
        } else if s.len() > MAX_XML {
            Err(SkipReason::TooLarge)
        } else {
            Ok(Opened::Xml(s))
        };
    }
    if start.starts_with('{') {
        if videopsalm::is_songbook(start) {
            return Ok(Opened::VideoPsalm(s));
        }
        let v: serde_json::Value =
            serde_json::from_str(start).map_err(|e| SkipReason::Unreadable(e.to_string()))?;
        return match v.get("hymns") {
            Some(serde_json::Value::Object(_)) => Ok(Opened::Json(Format::HymnMapJson, v)),
            Some(serde_json::Value::Array(_)) => Ok(Opened::Json(Format::HymnListJson, v)),
            _ => Err(SkipReason::UnknownFormat),
        };
    }
    // A song in plain text may start with "[Verse 1]", so only a list that reads is one.
    if start.starts_with('[')
        && let Ok(v @ serde_json::Value::Array(_)) = serde_json::from_str(start)
    {
        return if book_json::is_array_of_hymns(&v) {
            Ok(Opened::Json(Format::HymnArrayJson, v))
        } else if song_list::is_list(&v) {
            Ok(Opened::Json(Format::SongListJson, v))
        } else {
            Err(SkipReason::UnknownFormat)
        };
    }
    if s.len() > MAX_TEXT {
        return Err(SkipReason::TooLarge);
    }
    Ok(Opened::Text(book_text::recognise(&s), s))
}

/// What a file is, by its content. `None` when it is nothing Rhema reads.
pub fn recognise(f: &SourceFile) -> Option<Format> {
    Some(match open(f).ok()? {
        Opened::Bundle => Format::Bundle,
        Opened::Xml(_) => Format::OpenLyrics,
        Opened::ProPresenter(_) => Format::ProPresenter,
        Opened::VideoPsalm(_) => Format::VideoPsalm,
        Opened::Database(Database::OpenLp, _) => Format::OpenLp,
        Opened::Database(..) => Format::EasyWorship,
        Opened::Zip(f, _) | Opened::Binary(f) => f,
        Opened::Json(f, _) | Opened::Text(f, _) => f,
    })
}

/// Reads every file into songs. Formats are recognised by content and may be mixed.
pub fn read_files(sources: &Sources, options: &ReadOptions) -> Result<Incoming, ReadError> {
    let mut out = Incoming {
        skipped: sources.skipped.clone(),
        ..Incoming::default()
    };
    let mut hymns = book::Collector::new(options);
    // EasyWorship's two halves, matched once every file is known.
    let mut songs: Vec<(&str, foreign::Database)> = Vec::new();
    let mut words: Vec<(&str, foreign::Database)> = Vec::new();
    for f in &sources.files {
        let skip = |reason| Skipped {
            source: f.name.clone(),
            title: None,
            reason,
        };
        let opened = match open(f) {
            Ok(o) => o,
            Err(reason) => {
                out.skipped.push(skip(reason));
                continue;
            }
        };
        if let Opened::Json(format, _) | Opened::Text(format, _) = &opened
            && format.is_hymn_book()
            && options.book.is_none()
        {
            return Err(ReadError::NeedsBook(*format));
        }
        let one = match opened {
            Opened::Bundle => bundle::read(&f.bytes, &f.name, &mut out).map(|()| None),
            Opened::Zip(format, names) => match format {
                Format::EasyWorship => {
                    easyworship::read_schedule_zip(&f.bytes, &f.name, options, &mut out)
                }
                Format::ProPresenter => {
                    propresenter::read_zip(&f.bytes, &names, &f.name, options, &mut out)
                }
                _ => videopsalm::read_zip(&f.bytes, &names, &f.name, options, &mut out),
            }
            .map(|()| None),
            Opened::Database(Database::OpenLp, db) => {
                openlp::read(&db, &f.name, options, &mut out).map(|()| None)
            }
            Opened::Database(Database::EasyWorshipSongs, db) => {
                songs.push((&f.name, db));
                Ok(None)
            }
            Opened::Database(Database::EasyWorshipWords, db) => {
                words.push((&f.name, db));
                Ok(None)
            }
            Opened::Binary(Format::EasyWorship) => {
                easyworship::read_old_schedule(&f.bytes, &f.name, options, &mut out).map(|()| None)
            }
            Opened::Binary(_) => {
                propresenter::read_seven(&f.bytes, &f.name, options, &mut out).map(|()| None)
            }
            Opened::ProPresenter(s) => {
                propresenter::read_xml(&s, &f.name, options, &mut out).map(|()| None)
            }
            Opened::VideoPsalm(s) => {
                videopsalm::read(&s, &f.name, options, &mut out).map(|()| None)
            }
            Opened::Xml(s) => openlyrics::read(&s, &f.name, options).map(Some),
            Opened::Json(Format::HymnListJson, v) => {
                book_json::read_list(&v, &f.name, &mut hymns);
                Ok(None)
            }
            Opened::Json(Format::HymnArrayJson, v) => {
                book_json::read_array(&v, &f.name, &mut hymns);
                Ok(None)
            }
            Opened::Json(Format::SongListJson, v) => {
                song_list::read(&v, &f.name, options, &mut out);
                Ok(None)
            }
            Opened::Json(_, v) => {
                book_json::read_map(&v, &f.name, &mut hymns);
                Ok(None)
            }
            Opened::Text(Format::PlainText, s) if options.book.is_none() => {
                text::read(&s, &f.name, options).map(Some)
            }
            Opened::Text(format, s) => {
                book_text::read(&s, format, &f.name, &mut hymns);
                Ok(None)
            }
        };
        match one {
            Ok(song) => out.songs.extend(song),
            Err(reason) => out.skipped.push(skip(reason)),
        }
    }
    // Several profiles are listed folder by folder, so the halves are in the same order.
    let matched = songs.len() == words.len();
    for (i, (name, db)) in songs.iter().enumerate() {
        let half = words.get(i).filter(|_| matched).map(|(_, w)| &**w);
        if let Err(reason) = easyworship::read_database(db, half, name, options, &mut out) {
            out.skipped.push(Skipped {
                source: (*name).to_owned(),
                title: None,
                reason,
            });
        }
    }
    if songs.is_empty() {
        out.skipped.extend(words.iter().map(|(name, _)| Skipped {
            source: (*name).to_owned(),
            title: None,
            reason: SkipReason::NeedsSongs,
        }));
    }
    hymns.finish(&mut out);
    Ok(out)
}
