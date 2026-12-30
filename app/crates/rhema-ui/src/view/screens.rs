//! Column 4: what is on screen (UI-82–94): Main output, Preview and Live display.
//!
//! The monitors show the compositor's own frames: Main output is the very picture the chosen
//! output sends, and Preview is the staged verse drawn the same way.

use rhema_core::{Action, ClearMode, LiveContent, OperatorVia, OutputState};
use rune::{El, Pixels, ScrollSpec, col, el, icon, row, text};

use super::outputs::{picture, status_colour};
use super::widgets::{Size, Variant, button, choice, disabled, dot, grow, header_sub, menu, zone, zone_header};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, dispatch, icons, outputs};

/// A monitor: a real picture, 16:9, letterboxed on black, with a badge when the verse is split
/// (UI-97).
fn monitor(key: &str, px: Option<&Pixels>, col_w: f32, badge: Option<String>, over: Option<El>) -> El {
    let t = &*NAVE;
    let w = (col_w - 2.0 * sp::S4).max(0.0);
    let hgt = (w * 9.0 / 16.0).round();
    let mut m = picture(px, w, hgt).key(key.to_owned()).role("img");
    if let Some(words) = badge {
        let badge = row().key(format!("{key}-parts")).h(20.0).px(7.0).radius(r::XS).fill(t.scrim).items_center().child(text(words).font(ty::BADGE).color(t.ink));
        m = m.child(row().absolute(0.0, sp::S2).w(w).pr(sp::S2).justify_end().child(badge));
    }
    if let Some(o) = over {
        m = m.child(col().absolute(0.0, 0.0).size(w, hgt).items_center().justify_end().child(o));
    }
    // The outline sits on a wrapper so the monitor's rounded clip doesn't cut it (DS-19).
    el().radius(r::MD).child(m)
}

/// Which output the Main output panel shows (UI-82).
fn output_menu(s: &AppState) -> El {
    let shown = s.outputs.settings.monitored().map(|o| o.id);
    let mut m = menu("output-menu").absolute(sp::S2, sp::ZONE_HEADER - sp::S1).w(300.0);
    for o in &s.outputs.settings.outputs {
        let id = o.id;
        m = m.child(choice(format!("output-pick-{}", id.0), "menuitemradio", &o.name, Some(s.outputs.status_line(id)), shown == Some(id)).on_press(move |s: &mut AppState| outputs::set_monitor(s, id)));
    }
    m.child(choice("output-menu-edit".into(), "menuitem", "Set up outputs…", None, false).on_press(|s: &mut AppState| outputs::open(s, None)))
        .on_escape(|s: &mut AppState, _: &mut rune::Tx| s.outputs.menu_open = false)
}

/// Why the shown output is not on screen, with a way to fix it (UI-85).
fn not_showing(s: &AppState) -> Option<El> {
    let t = &*NAVE;
    let o = s.outputs.settings.monitored()?;
    let id = o.id;
    let state = s.outputs.report(id).state;
    if state == OutputState::Live || s.outputs.control.is_none() {
        return None;
    }
    let why = match &state {
        OutputState::Off => "it is turned off".to_owned(),
        OutputState::Opening => "it is starting".to_owned(),
        _ => s.outputs.status_line(id),
    };
    Some(
        row()
            .key("not-showing")
            .role("status")
            .w_full()
            .h(32.0)
            .pl(sp::S3)
            .pr(sp::S1)
            .gap(sp::S2)
            .items_center()
            .fill(t.bg)
            .child(dot(7.0, status_colour(&state)))
            .child(text(format!("Not showing — {why}")).font(ty::META).color(t.soft).shrink().truncate())
            .child(grow())
            .child(button(Some("Fix in Outputs"), None, Variant::Quiet, Size::Small).key("fix-output").on_press(move |s: &mut AppState| outputs::open(s, Some(id)))),
    )
}

pub fn main_output(s: &AppState, col_w: f32) -> El {
    let t = &*NAVE;
    let core = &s.core;
    let cleared = matches!(core.live.content, LiveContent::Cleared(_));
    let badge = if core.black {
        row()
            .gap(6.0)
            .items_center()
            .child(text("Black").font(ty::BADGE).color(t.soft))
    } else if !core.on_air {
        row()
            .gap(6.0)
            .items_center()
            .child(text("Off air").font(ty::BADGE).color(t.mute))
    } else if cleared {
        row()
            .gap(6.0)
            .items_center()
            .child(text("Cleared").font(ty::BADGE).color(t.soft))
    } else {
        row()
            .gap(6.0)
            .items_center()
            .child(dot(7.0, t.live_text))
            .child(text("On air").font(ty::BADGE).color(t.live_text))
    };
    let shown = s.outputs.settings.monitored();
    let name = shown.map(|o| o.name.clone()).unwrap_or_default();
    let mut header = zone_header("Main output", None)
        .child(
            row()
                .key("output-picker")
                .role("button")
                .label(format!("Showing {name}. Choose output"))
                .focusable(true)
                .h(28.0)
                .px(6.0)
                .gap(sp::S1)
                .radius(r::SM)
                .shrink()
                .min_w(0.0)
                .items_center()
                .hover_fill(t.well)
                .help("Choose which output this shows")
                .child(text(name).font(ty::META).color(t.mute).shrink().truncate())
                .child(icon(&icons::DOWN, sp::ICON).color(t.mute))
                .on_press(|s: &mut AppState| s.outputs.menu_open = !s.outputs.menu_open),
        )
        .child(grow());
    if core.auto {
        header = header.child(
            row()
                .h(20.0)
                .px(7.0)
                .radius(r::XS)
                .fill(t.sel)
                .items_center()
                .child(text("Auto").font(ty::BADGE).color(t.accent))
                .help("Auto is on: detections can go on screen by themselves"),
        );
    }
    let header = header.child(badge.key("output-badge").pr(10.0));

    let (page, pages) = core.live_page();
    let live_on_screen = core.on_air && !core.black && !cleared && shown.is_some_and(|o| s.outputs.report(o.id).state == OutputState::Live || s.outputs.control.is_none());
    let px = shown.and_then(|o| s.outputs.pictures.get(&o.id));
    let over = not_showing(s);
    let cut_off: Vec<&str> = s.outputs.settings.outputs.iter().filter(|o| s.outputs.report(o.id).cut_off).map(|o| o.name.as_str()).collect();
    let middle = if let [name, ..] = cut_off[..] {
        text(if cut_off.len() == 1 { format!("Words cut off on {name}") } else { format!("Words cut off on {} outputs", cut_off.len()) }).color(t.warn)
    } else if let Some(line) = s.outputs.part_line((page, pages)) {
        text(line).color(t.soft)
    } else {
        text("")
    };
    let middle = middle.font(ty::META).shrink().truncate().key("live-part");
    let back = if page > 0 { "Previous part (←)" } else { "Previous verse on screen (←)" };
    let on = if page + 1 < pages { "Next part (→)" } else { "Next verse on screen (→)" };
    let controls = row()
        .mt(sp::S3)
        .gap(6.0)
        .items_center()
        .child(
            button(Some("Lexicon"), None, Variant::Neutral, Size::Small)
                .key("lexicon")
                .on_press(|s: &mut AppState| s.toast("Lexicon is not built yet")),
        )
        .child(grow())
        .child(middle)
        .child(
            button(None, Some(&icons::LEFT), Variant::Neutral, Size::Small)
                .key("live-prev")
                .label(back)
                .help(back)
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::VersePrev, OperatorVia::Ui);
                }),
        )
        .child(
            button(None, Some(&icons::RIGHT), Variant::Neutral, Size::Small)
                .key("live-next")
                .label(on)
                .help(on)
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::VerseNext, OperatorVia::Ui);
                }),
        );
    // The big picture's own part, which stays on its last while another output goes on.
    let own = shown.filter(|_| pages > 1).and_then(|o| s.outputs.parts.at(o.id, page)).filter(|p| p.1 > 1);
    let mut pic = monitor("monitor-main", px, col_w, own.map(|(p, n)| format!("{}/{n}", p + 1)), over);
    if live_on_screen {
        pic = pic.outline(2.0, 0.0, t.live);
    }
    let z = zone("main-output").child(header).child(col().px(sp::S4).pb(sp::S4).child(pic).child(controls));
    if s.outputs.menu_open { z.child(output_menu(s)) } else { z }
}

pub fn preview(s: &AppState, col_w: f32) -> El {
    let t = &*NAVE;
    let mut header = zone_header("Preview", None).child(grow());
    if let Some(p) = s.core.preview {
        header = header.child(header_sub(s.label(p)));
    } else if s.ui.one_click_live {
        header = header.child(header_sub("One-click live"));
    }
    let info = &s.outputs.preview_info;
    let empty = s.core.preview.is_none().then(|| {
        row().h(28.0).mb(sp::S3).px(sp::S3).radius(r::SM).fill(t.scrim).items_center().child(text("Click a verse to stage it here.").font(ty::BASE_MEDIUM).color(t.ink))
    });
    let show = button(
        Some("Show on screen"),
        None,
        Variant::Primary,
        Size::Regular,
    )
    .key("show-on-screen")
    .help("Show on screen (Enter)")
    .on_press(|s: &mut AppState| {
        dispatch(s, Action::PresentPreview, OperatorVia::Ui);
    });
    let show = if s.core.preview.is_some() {
        show
    } else {
        disabled(show)
    };
    let mut controls = row().mt(sp::S3).gap(6.0).items_center();
    // A muted note in the controls row, so the zone height never changes (UI-81, UI-89).
    let missing_second = match (&s.core.secondary, s.core.preview) {
        (Some(sec), Some(p)) if s.bible().text(sec, p.first()).is_none() => {
            Some(format!("Not in {sec}"))
        }
        _ => None,
    };
    if s.core.preview.is_some() && info.cut_off {
        controls = controls.child(text("Some words will not fit").font(ty::META).color(t.warn).shrink().truncate());
    } else if let Some(note) = missing_second {
        controls = controls.child(text(note).font(ty::META).color(t.mute).shrink().truncate());
    } else if let Some(parts) = s.core.preview.and_then(|_| s.outputs.preview_line()) {
        controls = controls.child(text(parts).key("preview-parts").font(ty::META).color(t.mute).shrink().truncate());
    } else if !s.core.on_air && s.core.preview.is_some() {
        controls = controls.child(
            text("LIVE is off — press L to put it on air")
                .font(ty::META)
                .color(t.mute)
                .shrink()
                .truncate(),
        );
    }
    controls = controls.child(grow()).child(show);
    zone("preview").child(header).child(
        col()
            .px(sp::S4)
            .pb(sp::S4)
            .child(monitor("monitor-preview", s.outputs.preview.as_ref(), col_w, None, empty))
            .child(controls),
    )
}

pub fn live_display(s: &AppState) -> El {
    let t = &*NAVE;
    let core = &s.core;
    let header = zone_header("Live display", None)
        .child(grow())
        .child(header_sub("What the screen shows now"));
    let state_line = |msg: &str| {
        col()
            .mx(sp::S2)
            .px(sp::S2)
            .child(text(msg.to_owned()).font(ty::BASE_MEDIUM).color(t.mute))
    };
    let body = if core.black {
        state_line("Black")
    } else {
        match &core.live.content {
            LiveContent::Cleared(_) if core.live.rev.0 == 0 => state_line("Nothing on screen"),
            LiveContent::Cleared(ClearMode::Black) => state_line("Cleared to black"),
            LiveContent::Cleared(_) => state_line("Cleared — background only"),
            LiveContent::Scripture {
                passage, verses, ..
            } => {
                let many = verses.len() > 1;
                let mut block = col()
                    .key("on-screen")
                    .role("status")
                    .mx(sp::S2)
                    .pt(12.0)
                    .pb(14.0)
                    .px(sp::S2)
                    .radius(r::MD)
                    .fill(t.live_tint_soft)
                    .child(
                        row()
                            .gap(sp::S2)
                            .items_center()
                            .mb(sp::S2)
                            .child(dot(7.0, t.live_text))
                            .child(
                                text(format!("On screen · {}", s.label(*passage)))
                                    .font(ty::LIVE_HEADING)
                                    .color(t.live_text),
                            )
                            .child(grow())
                            .child(match s.outputs.part_line(core.live_page()) {
                                Some(line) => text(line).font(ty::META).color(t.soft),
                                None => el(),
                            }),
                    );
                for v in verses {
                    let mut line = col().gap(2.0);
                    let body = if many {
                        format!("{}  {}", v.verse.verse, v.primary)
                    } else {
                        v.primary.to_string()
                    };
                    line = line.child(text(body).font(ty::SCRIPTURE_LIVE).color(t.ink).wrap());
                    if let Some(sec) = &v.secondary {
                        line = line.child(
                            text(sec.to_string())
                                .font(ty::SCRIPTURE_LIVE)
                                .color(t.soft)
                                .wrap(),
                        );
                    }
                    block = block.child(line.mb(if many { 6.0 } else { 0.0 }));
                }
                if !core.on_air {
                    block = block.child(
                        text("Off air: outputs show standby until LIVE is on.")
                            .font(ty::META)
                            .color(t.mute)
                            .mt(sp::S2),
                    );
                }
                col()
                    .key("live-display-scroll")
                    .grow(1.0)
                    .min_h(0.0)
                    .pb(sp::S2)
                    .scroll(ScrollSpec::default())
                    .child(block)
            }
        }
    };
    zone("live-display")
        .grow(1.0)
        .flex_basis(0.0)
        .child(header)
        .child(body)
}
