//! About: the version, and the licences of everything Rhema is made with.

use rune::{El, col, row, text};

use super::super::widgets::{grow, header_sub, zone, zone_header};
use super::parts::{body, choice, choices, group};
use crate::AppState;
use crate::theme::{NAVE, sp, ty};

const LIST_W: f32 = 360.0;

/// What is listed: a name, a word about it, and its text; Bibles come from the installed ones.
enum Text {
    Is(&'static str),
    Bibles,
}

const LICENCES: &[(&str, &str, Text)] = &[
    ("Bible translations", "Who allows their use", Text::Bibles),
    (
        "Inter",
        "Font on the outputs",
        Text::Is(include_str!(
            "../../../../rhema-program/assets/fonts/OFL-inter.txt"
        )),
    ),
    (
        "Newsreader",
        "Font for scripture",
        Text::Is(include_str!(
            "../../../../rhema-program/assets/fonts/OFL-newsreader.txt"
        )),
    ),
    (
        "Instrument Sans",
        "Font of this window",
        Text::Is(include_str!(
            "../../../../rhema-program/assets/fonts/OFL-instrumentsans.txt"
        )),
    ),
    (
        "Rune",
        "Draws this window",
        Text::Is(include_str!("../../../assets/rune-licence.txt")),
    ),
    (
        "Hugeicons",
        "Icons of this window",
        Text::Is(include_str!("../../../assets/hugeicons-licence.txt")),
    ),
    (
        "Other software",
        "Parts and their licences",
        Text::Is(include_str!("../../../assets/software.txt")),
    ),
];

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let at = s.ui.settings.licence.min(LICENCES.len() - 1);
    let rows = LICENCES.iter().enumerate().map(|(i, (name, about, _))| {
        choice(format!("licence-{i}"), name, about, None, i == at)
            .on_press(move |s: &mut AppState| s.ui.settings.licence = i)
    });
    let os = format!("{} {}", system(), std::env::consts::ARCH);
    let left = zone("settings-about")
        .w(LIST_W)
        .h(hgt)
        .child(zone_header("About", None))
        .child(
            body("about")
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text(format!("Rhema {}", env!("CARGO_PKG_VERSION")))
                                .key("version")
                                .font(ty::BASE_MEDIUM)
                                .color(t.ink),
                        )
                        .child(text(format!("For {os}")).font(ty::META).color(t.mute)),
                )
                .child(group("Made with", [choices(rows)])),
        );
    let (name, _, what) = &LICENCES[at];
    let text_of = match what {
        Text::Is(l) => (*l).to_owned(),
        Text::Bibles => bibles(s),
    };
    // One element a paragraph: only what is on screen is laid out.
    let paras = text_of
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            text(p.to_owned())
                .font(ty::BASE)
                .color(t.soft)
                .wrap()
                .max_w(760.0)
        });
    let right = zone("settings-licence")
        .w(room - LIST_W - sp::S2)
        .h(hgt)
        .child(
            zone_header(name, None)
                .child(grow())
                .child(header_sub("Licence")),
        )
        .child(
            body(&format!("licence-text-{at}"))
                .gap(sp::S3)
                .children(paras),
        );
    row().gap(sp::S2).child(left).child(right)
}

fn system() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        o => o,
    }
}

fn bibles(s: &AppState) -> String {
    let all = s.bible().translations();
    let lines = all.iter().map(|c| match s.bible().about(c) {
        Some(a) => format!("{} ({c})\n{}", a.title, a.licence),
        None => c.to_string(),
    });
    lines.collect::<Vec<_>>().join("\n\n")
}
