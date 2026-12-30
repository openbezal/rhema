//! Saved data: files in and out, and what this computer keeps.

use rune::{El, Tx, row, text};

use super::super::widgets::{Size, Variant, button, disabled, zone, zone_header};
use super::parts::{body, group, half, note, setting, state_line};
use crate::AppState;
use crate::data::{self, DataRequest};
use crate::settings::KeyState;
use crate::theme::{NAVE, sp, ty};

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let w = half(room);
    if s.ui.data.folder.is_none() {
        let z = zone("settings-files")
            .w(room)
            .h(hgt)
            .child(zone_header("Saved data", None));
        return row()
            .child(z.child(body("files").child(note("This is a demo, so nothing is saved."))));
    }
    row()
        .gap(sp::S2)
        .child(files(s).w(w).h(hgt))
        .child(kept(s).w(w).h(hgt))
}

fn act(key: &str, label: &str) -> El {
    button(Some(label), None, Variant::Neutral, Size::Small).key(key.to_owned())
}

fn files(s: &AppState) -> El {
    let mut bring = vec![setting(
        "Settings or themes from a file",
        "A file saved from Rhema, here or on another computer. Stop listening and go off air first.",
        act("data-import", "Import…")
            .on_press(|_: &mut AppState, tx: &mut Tx| data::open_import(tx)),
    )];
    if s.ui.data.old_app {
        bring.push(setting(
            "Settings from the previous Rhema",
            "The version you used before is still on this computer.",
            act("data-old-app", "Import…").on_press(data::open_old_import),
        ));
    }
    zone("settings-files").child(zone_header("Files", None)).child(
        body("files")
            .child(group(
                "Save to a file",
                [
                    setting(
                        "This session",
                        "Transcript, queue, detections and what was shown, to open again or keep.",
                        act("data-session", "Save…").on_press(|s: &mut AppState| data::ask(s, DataRequest::CaptureSession)),
                    ),
                    setting(
                        "Settings and themes",
                        "To set up another computer. Your key, microphone and access code are never in it, nor are theme pictures: export a theme on its own to include its picture.",
                        act("data-settings", "Save…").on_press(|_: &mut AppState, tx: &mut Tx| data::save_preferences(tx)),
                    ),
                    setting(
                        "Problem report",
                        "What Rhema wrote down about itself lately, to send to whoever helps you. Keys and codes are taken out.",
                        act("data-diagnostics", "Save…").on_press(|_: &mut AppState, tx: &mut Tx| data::save_diagnostics(tx)),
                    ),
                ],
            ))
            .child(group("Bring in", bring)),
    )
}

fn kept(s: &AppState) -> El {
    let t = &*NAVE;
    let folder =
        s.ui.data
            .folder
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
    let own = s
        .services
        .themes
        .all()
        .iter()
        .filter(|t| !t.builtin)
        .count();
    let fact = |what: &str, says: String| {
        row()
            .gap(sp::S4)
            .min_h(22.0)
            .child(text(what.to_owned()).font(ty::BASE).color(t.mute).w(96.0))
            .child(
                text(says)
                    .font(ty::BASE)
                    .color(t.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
    };
    let key = match s.ui.settings.key {
        KeyState::Saved => "In the password store, not in this folder",
        KeyState::FromEnvironment => "From the environment, not kept by Rhema",
        KeyState::ThisTimeOnly => "Only until you close Rhema",
        KeyState::Unknown | KeyState::Missing | KeyState::Unreadable => "None saved",
    };
    let mut facts = vec![
        fact(
            "Settings",
            if s.ui.data.unreadable.is_some() {
                "Could not be read"
            } else {
                "Saved as you change them"
            }
            .into(),
        ),
        fact(
            "Themes",
            match own {
                0 => "None of your own yet".into(),
                1 => "1 of your own, with its picture".into(),
                n => format!("{n} of your own, with their pictures"),
            },
        ),
        fact(
            "Sessions",
            if s.ui.data.not_saving.is_some() {
                "Not being saved"
            } else {
                "Saved as they happen, on this computer only"
            }
            .into(),
        ),
        fact("Key", key.into()),
    ];
    if s.ui.data.unreadable_themes > 0 {
        facts.push(
            state_line(
                t.warn,
                format!(
                    "{} Rhema keeps what is in the file and leaves it out of your themes.",
                    data::unreadable_themes(s.ui.data.unreadable_themes)
                ),
            )
            .key("unreadable-themes"),
        );
    }
    let live = s.core.on_air || crate::settings::listening(s);
    let mut reset = act("data-reset", "Reset…").on_press(data::open_reset);
    let mut about = "Listening, detection, display and remote control go back to how they started. Your themes, translations, sessions and key stay.";
    if live && s.ui.data.unreadable.is_none() {
        reset = disabled(reset);
        about = "Stop listening and go off air first.";
    }
    zone("settings-kept")
        .child(zone_header("On this computer", None))
        .child(
            body("kept")
                .child(group("Kept", facts))
                .child(group(
                    "Folder",
                    [setting(
                        "Rhema’s data",
                        &folder,
                        act("data-folder", "Open").on_press(|s: &mut AppState, tx: &mut Tx| {
                            if let Some(dir) = s.ui.data.folder.clone()
                                && tx.open_path(dir).is_err()
                            {
                                s.toast("The folder could not be opened");
                            }
                        }),
                    )],
                ))
                .child(group(
                    "Start over",
                    [setting("Reset settings", about, reset)],
                )),
        )
}
