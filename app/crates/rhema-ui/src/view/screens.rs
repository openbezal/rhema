//! Column 4: what is on screen (UI-82–94): Main output, Preview and Live display.
//!
//! The monitors draw the verse in Rune directly for now; they switch to the compositor's frame
//! (`El::pixels`) when `rhema-output` lands, so Main output shows exactly what outputs send.

use rhema_core::{Action, ClearMode, LiveContent, OperatorVia, Passage};
use rune::{El, ScrollSpec, col, el, icon, row, text};

use super::widgets::{
    Size, Variant, button, disabled, dot, grow, header_sub, screen_bg, zone, zone_header,
};
use crate::theme::{NAVE, program, r, sp, ty};
use crate::{AppState, dispatch, icons};

/// What a monitor draws.
enum Frame {
    Verse {
        label: String,
        text: String,
        second: Option<String>,
    },
    Background,
    Black,
    Empty(&'static str),
}

fn monitor(key: &str, frame: Frame, col_w: f32, on_air: bool, dim: bool) -> El {
    let t = &*NAVE;
    let w = (col_w - 2.0 * sp::S4).max(0.0);
    let hgt = (w * 9.0 / 16.0).round();
    let mut m = el()
        .key(key.to_owned())
        .role("img")
        .size(w, hgt)
        .radius(r::MD)
        .clip_rounded(r::MD);
    m = match &frame {
        Frame::Black => m.fill(rune::Color::BLACK),
        _ => m.child(screen_bg(w, hgt)),
    };
    match frame {
        Frame::Verse {
            label,
            text: body,
            second,
        } => {
            let mut plate = col()
                .w(w * 0.88)
                .py(hgt * 0.0533)
                .px(w * 0.88 * 0.045)
                .radius(6.0)
                .fill(program::plate())
                .child(
                    text(label)
                        .font(ty::PROGRAM_LABEL)
                        .color(program::label())
                        .mb(5.0),
                )
                .child(
                    text(body)
                        .font(ty::PROGRAM_TEXT)
                        .color(program::text())
                        .wrap()
                        .max_lines(3),
                );
            if let Some(sec) = second {
                plate = plate.child(
                    text(sec)
                        .font(ty::PROGRAM_TEXT)
                        .color(program::label())
                        .wrap()
                        .max_lines(2)
                        .mt(3.0),
                );
            }
            m = m.child(
                col()
                    .absolute(0.0, 0.0)
                    .size(w, hgt)
                    .items_center()
                    .justify_end()
                    .pb(hgt * 0.08)
                    .child(plate)
                    .opacity(if dim { 0.4 } else { 1.0 }),
            );
        }
        Frame::Empty(msg) => {
            m = m.child(
                col()
                    .absolute(0.0, 0.0)
                    .size(w, hgt)
                    .items_center()
                    .justify_center()
                    .child(text(msg).font(ty::BASE_MEDIUM).color(program::label())),
            );
        }
        Frame::Background | Frame::Black => {}
    }
    // The outline sits on a wrapper so the monitor's rounded clip doesn't cut it (DS-19).
    let mut frame_el = el().radius(r::MD).child(m);
    if on_air {
        frame_el = frame_el.outline(2.0, 0.0, t.live);
    }
    frame_el
}

fn verse_frame(s: &AppState, p: Passage) -> Frame {
    let bible = s.bible();
    let label = format!("{} · {}", s.label(p).to_uppercase(), s.core.primary);
    let text_of = |code: &rhema_core::TranslationCode| {
        p.verses()
            .filter_map(|v| bible.text(code, v))
            .map(|t| t.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let second = s
        .core
        .secondary
        .as_ref()
        .map(text_of)
        .filter(|t| !t.is_empty());
    Frame::Verse {
        label,
        text: text_of(&s.core.primary),
        second,
    }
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
    let mut header = zone_header("Main output", None)
        .child(
            icon(&icons::DOWN, sp::ICON)
                .color(t.mute)
                .label("Choose output")
                .help("Choose which output this mirrors"),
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

    let frame = if core.black {
        Frame::Black
    } else {
        match &core.live.content {
            LiveContent::Scripture { passage, .. } => verse_frame(s, *passage),
            LiveContent::Cleared(ClearMode::Black) => Frame::Black,
            LiveContent::Cleared(_) => Frame::Background,
        }
    };
    let live_on_screen = core.on_air && !core.black;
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
        .child(
            button(None, Some(&icons::LEFT), Variant::Neutral, Size::Small)
                .key("live-prev")
                .label("Previous verse on screen")
                .help("Previous verse on screen (←)")
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::VersePrev, OperatorVia::Ui);
                }),
        )
        .child(
            button(None, Some(&icons::RIGHT), Variant::Neutral, Size::Small)
                .key("live-next")
                .label("Next verse on screen")
                .help("Next verse on screen (→)")
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::VerseNext, OperatorVia::Ui);
                }),
        );
    zone("main-output").child(header).child(
        col()
            .px(sp::S4)
            .pb(sp::S4)
            .child(monitor(
                "monitor-main",
                frame,
                col_w,
                live_on_screen,
                !core.on_air,
            ))
            .child(controls),
    )
}

pub fn preview(s: &AppState, col_w: f32) -> El {
    let t = &*NAVE;
    let mut header = zone_header("Preview", None).child(grow());
    if let Some(p) = s.core.preview {
        header = header.child(header_sub(s.label(p)));
    } else if s.ui.one_click_live {
        header = header.child(header_sub("One-click live"));
    }
    let frame = match s.core.preview {
        Some(p) => verse_frame(s, p),
        None => Frame::Empty("Click a verse to stage it here."),
    };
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
    if let Some(note) = missing_second {
        controls = controls.child(text(note).font(ty::META).color(t.mute).shrink().truncate());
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
            .child(monitor("monitor-preview", frame, col_w, false, false))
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
                            ),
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
