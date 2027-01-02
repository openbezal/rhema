//! Installs and removes Rhema on Windows: the installer is Rhema itself with its files attached
//! (packaging/windows.sh). It goes into the user's own programs, so nobody is asked for a password.

use rune_update::win_install::ProductSpec;
use rune_update::win_install::cli::{WinInstallHostOptions, run_if_asked_with_options};

/// What Windows knows Rhema by. The previous Rhema is listed under another name.
fn product() -> ProductSpec {
    ProductSpec::new("Rhema", "com.openbezal.rhema", "rhema.exe", env!("CARGO_PKG_VERSION"))
        .with_scheme("")
        .with_app_artifact("rhema", "desktop")
        .with_publisher("openbezal")
        .with_homepage("https://openrhema.com")
}

/// Before anything else in `main`. Returns at once when Rhema is simply opened. Removing Rhema
/// leaves the user's songs, themes and settings.
pub fn install_if_asked() {
    run_if_asked_with_options(|| Some(product()), || None, WinInstallHostOptions::new());
}
