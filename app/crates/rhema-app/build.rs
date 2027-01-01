//! Gives `rhema.exe` its icon, name and version. Other systems take them from the bundle.

use std::path::Path;

use rune_update::win_install::resources::{Resources, embed};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging");
    let (icon, manifest) = (from.join("Rhema.ico"), from.join("rhema.exe.manifest"));
    embed(&Resources::new(&icon, &manifest, "rhema.exe", env!("CARGO_PKG_VERSION")).names("Rhema", "Rhema", "openbezal")).unwrap();
}
