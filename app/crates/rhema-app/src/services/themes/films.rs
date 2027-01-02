//! Videos and animated GIFs for theme backgrounds. They can be large, so they are copied, hashed
//! and checked in small pieces, away from the desk's thread, and only their place and first
//! picture are kept in memory.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use rhema_output::video::{first_picture, is_gif};
use rhema_ui::themes::ChosenVideo;
use rune::Pixels;
use sha2::{Digest, Sha256};

use super::store::Assets;
use super::zip::PIECE;

/// The largest video. An hour of ordinary 1080p, and small enough for a theme file.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The size videos' first pictures are kept at: enough for the largest picture of a theme.
const FIRST: (u32, u32) = (1280, 720);

const TOO_BIG: &str = "This video is over 2 GB. Choose a smaller one.";
const GIF_TOO_BIG: &str = "This GIF is over 50 MB. Choose a smaller one, or save it as a video.";
const CANT_OPEN: &str = "The video could not be opened.";
const CANT_PLAY: &str = "This video can't be played on this computer. Choose an MP4 or MOV video, or an animated GIF.";

/// A video Rhema knows.
#[derive(Clone)]
pub struct Film {
    pub path: PathBuf,
    /// Its first picture, once decoded.
    pub first: Option<Pixels>,
}

/// The first picture, or why the file cannot be used. Takes a moment.
pub fn first(path: &Path) -> Result<Pixels, String> {
    let p = first_picture(path, FIRST).map_err(|e| {
        tracing::warn!(target: "rhema::themes", "a video cannot be played: {e}");
        CANT_PLAY.to_owned()
    })?;
    Ok(Pixels::from_shared(p.width, p.height, p.rgba))
}

/// The file name ending that tells the system how to read it. Only ever plain letters and digits.
fn ending(file: &Path) -> String {
    if is_gif(file) {
        return "gif".into();
    }
    let e = file.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if (2..=5).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()) { e } else { "mp4".into() }
}

fn hex(h: Sha256) -> String {
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A copy being made; removed again unless it is kept.
struct Part {
    file: File,
    path: PathBuf,
}
impl Part {
    fn new(dir: &Path) -> io::Result<Part> {
        if !dir.is_absolute() {
            return Err(io::ErrorKind::NotFound.into()); // the data folder is not known yet
        }
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{}.part", uuid::Uuid::new_v4()));
        Ok(Part { file: File::create(&path)?, path })
    }
    /// Give it its name. The same video may be there already.
    fn keep(self, dir: &Path, id: &str, ending: &str) -> io::Result<PathBuf> {
        self.file.sync_all()?;
        let to = dir.join(format!("{id}.{ending}"));
        let len = self.file.metadata()?.len();
        match std::fs::rename(&self.path, &to) {
            // Windows does not replace a file that is playing; it is the same one.
            Err(e) if std::fs::metadata(&to).map_or(true, |m| m.len() != len) => Err(e),
            _ => Ok(to),
        }
    }
}
impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Copy `from` into `to`, which is given up on when it cannot be written. Returns the SHA-256.
fn copy(mut from: impl Read, to: &mut Option<Part>) -> io::Result<String> {
    let (mut sum, mut piece) = (Sha256::new(), vec![0; PIECE]);
    loop {
        let n = match from.read(&mut piece) {
            Ok(0) => return Ok(hex(sum)),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        sum.update(&piece[..n]);
        if to.as_mut().is_some_and(|t| t.file.write_all(&piece[..n]).is_err()) {
            *to = None;
        }
    }
}

/// Check `file` and copy it beside the profile. When there is no room for a copy the file is used
/// where it is, and the theme remembers where that was.
pub fn take_in(file: &Path, assets: &dyn Assets) -> Result<ChosenVideo, String> {
    let meta = std::fs::metadata(file).map_err(|_| CANT_OPEN.to_owned())?;
    if !meta.is_file() {
        return Err(CANT_OPEN.into());
    }
    if meta.len() > MAX_BYTES {
        return Err(TOO_BIG.into());
    }
    if is_gif(file) && meta.len() > rhema_output::video::MAX_GIF_BYTES {
        return Err(GIF_TOO_BIG.into());
    }
    let first = first(file)?;
    let (dir, from) = (assets.folder(), File::open(file).map_err(|_| CANT_OPEN.to_owned())?);
    let mut part = Part::new(&dir).ok();
    let id = copy(from, &mut part).map_err(|_| CANT_OPEN.to_owned())?;
    let kept = part.and_then(|p| p.keep(&dir, &id, &ending(file)).ok());
    let source = kept.is_none().then(|| file.to_string_lossy().into_owned());
    assets.add_film(&id, Film { path: kept.unwrap_or_else(|| file.to_owned()), first: Some(first) });
    Ok(ChosenVideo { asset: id, source })
}

/// Take a video out of a theme file. It must be what its name says.
pub fn unpack(from: impl Read, name: &str, id: &str, assets: &dyn Assets) -> Result<(), String> {
    const NO_ROOM: &str = "There is no room on this computer for the theme's video.";
    let dir = assets.folder();
    let mut part = Some(Part::new(&dir).map_err(|_| NO_ROOM.to_owned())?);
    let got = copy(from, &mut part).map_err(|_| super::file::DAMAGED.to_owned())?;
    let part = part.ok_or(NO_ROOM)?;
    if got != id {
        return Err(super::file::DAMAGED.into());
    }
    let path = part.keep(&dir, id, &ending(Path::new(name))).map_err(|_| NO_ROOM.to_owned())?;
    // One this computer cannot play still belongs to the theme: it says so where it is used.
    assets.add_film(id, Film { first: first(&path).ok(), path });
    Ok(())
}

/// The videos in `dir`, by id. Unfinished copies from an earlier run are removed.
pub fn stored(dir: &Path) -> Vec<(String, PathBuf)> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    files
        .filter_map(|p| {
            if p.extension().is_some_and(|e| e == "part") {
                let _ = std::fs::remove_file(&p);
                return None;
            }
            let id = p.file_stem()?.to_str()?.to_owned();
            super::disk::is_hash(&id).then_some((id, p))
        })
        .collect()
}
