//! Settings > Shortcuts lists every shortcut there is.

use rhema_ui::settings::{Section, open};

#[test]
fn the_shortcuts_page_is_never_blank() {
    let mut rt = super::desk(false);
    rt.update(|s, _| open(s, Section::Shortcuts));
    super::settle(&mut rt);
    assert!(rt.find("shortcuts-service").is_some());
    assert!(rt.find("shortcuts-rest").is_some());
}
