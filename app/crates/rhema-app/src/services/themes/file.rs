//! The `.rhematheme` file (OUT-76): a zip of the theme document and the image it uses.

use std::path::Path;

use rhema_program::Theme;
use rhema_program::theme::{Background, SCHEMA_VERSION};

use super::zip::{self, Entry};
use super::store::Asset;

const DOCUMENT: &str = "theme.json";
const ASSETS: &str = "assets/";
/// Larger than any allowed image plus its document.
const MAX_FILE: u64 = 64 * 1024 * 1024;

const NOT_A_THEME: &str = "This isn't a Rhema theme file.";
const TOO_NEW: &str = "This theme was made by a newer version of Rhema. Update Rhema to use it.";
const DAMAGED: &str = "This theme file is damaged and can't be opened.";

/// The image `t` uses, if any.
pub fn asset_of(t: &Theme) -> Option<&str> {
    match &t.background {
        Background::Image { asset, .. } if !asset.is_empty() => Some(asset),
        _ => None,
    }
}

/// Write `t` to `path`, whole or not at all.
pub fn write(t: &Theme, asset: Option<&Asset>, path: &Path) -> Result<(), String> {
    let failed = |_| "The theme could not be saved there. Try another folder.".to_owned();
    let json = serde_json::to_vec_pretty(t).map_err(|_| "The theme could not be exported.".to_owned())?;
    let mut entries = vec![Entry { name: DOCUMENT.into(), bytes: json }];
    entries.extend(asset.map(|a| Entry { name: format!("{ASSETS}{}", a.id), bytes: a.bytes.to_vec() }));
    let part = path.with_extension("part");
    std::fs::write(&part, zip::write(&entries)).map_err(failed)?;
    std::fs::rename(&part, path).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        failed(e)
    })
}

/// Read a theme file. Nothing is kept: the caller does that once everything has checked out.
pub fn read(path: &Path) -> Result<(Theme, Option<Asset>), String> {
    let size = std::fs::metadata(path).map_err(|_| "The file could not be opened.".to_owned())?.len();
    if size > MAX_FILE {
        return Err(NOT_A_THEME.into());
    }
    let bytes = std::fs::read(path).map_err(|_| "The file could not be opened.".to_owned())?;
    if !bytes.starts_with(b"PK") {
        return Err(NOT_A_THEME.into());
    }
    let entries = zip::read(&bytes).ok_or(DAMAGED)?;
    let doc = entries.iter().find(|e| e.name == DOCUMENT).ok_or(NOT_A_THEME)?;
    let json: serde_json::Value = serde_json::from_slice(&doc.bytes).map_err(|_| DAMAGED)?;
    // The version is read first: a newer document may not parse as this one at all.
    let version = json.get("schema_version").and_then(|v| v.as_u64()).ok_or(NOT_A_THEME)?;
    if version > SCHEMA_VERSION as u64 {
        return Err(TOO_NEW.into());
    }
    let theme: Theme = serde_json::from_value(json).map_err(|_| DAMAGED)?;
    let asset = match asset_of(&theme) {
        None => None,
        Some(id) => {
            let name = format!("{ASSETS}{id}");
            let found = entries.iter().find(|e| e.name == name).ok_or("This theme file is missing its background image.")?;
            let asset = Asset::new(found.bytes.clone())?;
            if asset.id != id {
                return Err(DAMAGED.into());
            }
            Some(asset)
        }
    };
    Ok((theme.sanitized(), asset))
}
