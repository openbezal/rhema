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

#[test]
fn shortcuts_are_named_as_this_computers_keyboard_names_them() {
    use rhema_ui::keymap::{BUILDER, GROUPS};
    let keys: Vec<&str> = GROUPS.iter().chain([&BUILDER]).flat_map(|(_, keys)| *keys).map(|(k, _)| *k).collect();
    let mac = keys.iter().any(|k| k.contains(['⌘', '⇧']));
    let other = keys.iter().any(|k| k.contains("Ctrl+") || k.contains("Shift+"));
    assert_eq!((mac, other), (cfg!(target_os = "macos"), !cfg!(target_os = "macos")), "{keys:?}");
}
