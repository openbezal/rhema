//! The `.rhematheme` file (OUT-76): a zip of the theme document and the image or video it uses.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read};
use std::path::Path;

use rhema_program::Theme;
use rhema_program::theme::{Background, NEWEST_SCHEMA};

use super::films;
use super::store::{Asset, Assets, MAX_BYTES};
use super::zip::{Archive, Writer};

const DOCUMENT: &str = "theme.json";
const ASSETS: &str = "assets/";
const MAX_DOCUMENT: u64 = 1 << 20;

const CANT_OPEN: &str = "The file could not be opened.";
const NOT_A_THEME: &str = "This isn't a Rhema theme file.";
const TOO_NEW: &str = "This theme was made by a newer version of Rhema. Update Rhema to use it.";
pub const DAMAGED: &str = "This theme file is damaged and can't be opened.";

/// Write `t` to `path`, whole or not at all, with the image or video it uses.
pub fn write(t: &Theme, assets: &dyn Assets, path: &Path) -> Result<(), String> {
    let mut t = t.clone();
    // Where a file is on this computer means nothing on another, and is nobody else's business.
    if let Background::Video { source, .. } = &mut t.background {
        *source = None;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    pack(&t, assets, &part).inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    std::fs::rename(&part, path).map_err(|_| {
        let _ = std::fs::remove_file(&part);
        CANT_SAVE.to_owned()
    })
}

const CANT_SAVE: &str = "The theme could not be saved there. Try another folder.";

fn pack(t: &Theme, assets: &dyn Assets, to: &Path) -> Result<(), String> {
    let failed = |_: std::io::Error| CANT_SAVE.to_owned();
    // What it needs comes first, so that nothing is written for a theme that lacks it.
    let media: Option<(String, Box<dyn Read>)> = match (&t.background, t.background.asset()) {
        (Background::Video { .. }, Some(id)) => {
            const GONE: &str = "This theme's background video is missing, so it can't be exported.";
            let film = assets.film(id).ok_or(GONE)?;
            let file = File::open(&film.path).map_err(|_| GONE.to_owned())?;
            let ending = film.path.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
            Some((format!("{ASSETS}{id}.{ending}"), Box::new(file)))
        }
        (_, Some(id)) => {
            let a = assets.image(id).ok_or("This theme's background image is missing, so it can't be exported.")?;
            Some((format!("{ASSETS}{id}"), Box::new(std::io::Cursor::new(a.bytes))))
        }
        _ => None,
    };
    let json = serde_json::to_vec_pretty(t).map_err(|_| "The theme could not be exported.".to_owned())?;
    let mut zip = Writer::new(BufWriter::new(File::create(to).map_err(failed)?));
    zip.add(DOCUMENT, &json[..]).map_err(failed)?;
    if let Some((name, from)) = media {
        zip.add(&name, from).map_err(failed)?;
    }
    zip.finish().map_err(failed)?;
    Ok(())
}

/// Read a theme file and keep the image or video in it. The theme itself is not kept.
pub fn read(path: &Path, assets: &dyn Assets) -> Result<Theme, String> {
    let mut file = BufReader::new(File::open(path).map_err(|_| CANT_OPEN.to_owned())?);
    let mut start = [0; 2];
    if file.read_exact(&mut start).is_err() || &start != b"PK" {
        return Err(NOT_A_THEME.into());
    }
    let mut zip = Archive::open(file).ok_or(DAMAGED)?;
    let doc = zip.find(|n| n == DOCUMENT).ok_or(NOT_A_THEME)?;
    let doc = zip.bytes(&doc, MAX_DOCUMENT).ok_or(DAMAGED)?;
    let json: serde_json::Value = serde_json::from_slice(&doc).map_err(|_| DAMAGED)?;
    // The version is read first: a newer document may not parse as this one at all.
    let version = json.get("schema_version").and_then(|v| v.as_u64()).ok_or(NOT_A_THEME)?;
    if version > u64::from(NEWEST_SCHEMA) {
        return Err(TOO_NEW.into());
    }
    let mut theme: Theme = serde_json::from_value(json).map_err(|_| DAMAGED)?;
    if let Background::Video { source, .. } = &mut theme.background {
        *source = None; // a place on someone else's computer
    }
    if let Some(id) = theme.background.asset() {
        let name = format!("{ASSETS}{id}");
        if theme.background.video().is_some() {
            let found = zip.find(|n| n.strip_prefix(&name).is_some_and(|rest| rest.starts_with('.'))).ok_or("This theme file is missing its background video.")?;
            if found.len > films::MAX_BYTES {
                return Err(DAMAGED.into());
            }
            let video = zip.read(&found).map_err(|_| DAMAGED.to_owned())?;
            films::unpack(video, &found.name, id, assets)?;
        } else {
            let found = zip.find(|n| n == name).ok_or("This theme file is missing its background image.")?;
            let asset = Asset::new(zip.bytes(&found, MAX_BYTES as u64).ok_or(DAMAGED)?)?;
            if asset.id != id {
                return Err(DAMAGED.into());
            }
            assets.add_image(asset);
        }
    }
    Ok(theme.sanitized())
}
