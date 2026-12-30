//! Column 2: Direct references and Paraphrases (UI-48–66).

use rune::{El, ScrollSpec, col, row, text};

use super::widgets::{Size, Variant, button, grow, switch, zone, zone_header};
use crate::feeds::{Detection, Listen, Section, ago};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, dispatch, icons, pick, present, queue_passage};
use rhema_core::{Action, OperatorVia};

pub fn direct(s: &AppState) -> El {
    let list = &s.feeds.direct;
    let auto = s.core.auto;
    let mut header = zone_header("Direct references", Some(list.len()))
        .child(grow())
        .child(
            switch("auto", "Auto", auto)
                .help("Show new references on screen without clicking (⇧A)")
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::AutoToggle, OperatorVia::Ui);
                }),
        );
    if !list.is_empty() {
        header = header.child(clear_button("direct-clear", Section::Direct));
    }
    let empty = {
        let mut msg = "References the preacher says out loud — like \u{201c}John three sixteen\u{201d} — appear here. Turn on Auto to show them on screen without clicking.".to_owned();
        if !s.feeds.listen.is_running() && !matches!(s.feeds.listen, Listen::Stopped { .. }) {
            msg.push_str(" Start listening to detect references.");
        }
        msg
    };
    zone("direct")
        .grow(1.0)
        .flex_basis(0.0)
        .child(header)
        .child(items(s, Section::Direct, &empty))
}

pub fn paraphrases(s: &AppState, col_h: f32) -> El {
    let list = &s.feeds.paraphrases;
    let mut header = zone_header("Paraphrases", Some(list.len())).child(grow());
    if !list.is_empty() {
        header = header.child(clear_button("paraphrase-clear", Section::Paraphrase));
    }
    let empty = "When the preacher quotes or paraphrases scripture without saying the reference, likely verses show up here.";
    zone("paraphrases")
        .h(((col_h - sp::S2) * 0.44).floor())
        .child(header)
        .child(items(s, Section::Paraphrase, empty))
}

fn clear_button(key: &'static str, section: Section) -> El {
    button(Some("Clear"), None, Variant::Quiet, Size::Small)
        .key(key)
        .on_press(move |s: &mut AppState| {
            s.feeds.clear(section);
            let what = if section == Section::Direct {
                "Direct references"
            } else {
                "Paraphrases"
            };
            s.toast(format!("{what} cleared"));
        })
}

fn items(s: &AppState, section: Section, empty: &str) -> El {
    let t = &*NAVE;
    let list = s.feeds.list(section);
    if list.is_empty() {
        return col()
            .px(sp::S4)
            .pt(sp::S1)
            .child(text(empty.to_owned()).font(ty::BASE).color(t.mute).wrap());
    }
    let key = if section == Section::Direct {
        "direct-list"
    } else {
        "paraphrase-list"
    };
    col()
        .key(key)
        .grow(1.0)
        .min_h(0.0)
        .px(sp::S2)
        .pb(sp::S2)
        .scroll(ScrollSpec::default())
        .scroll_anchor()
        .children(
            list.iter()
                .enumerate()
                .map(|(i, d)| item(s, section, d, i == 0)),
        )
}

fn item(s: &AppState, section: Section, d: &Detection, newest: bool) -> El {
    let t = &*NAVE;
    let p = d.passage;
    let id = d.id;
    let on_air = s.core.on_air && s.core.live_passage().is_some_and(|l| l.same_as(&p));
    let (pct, pct_c) = match d.confidence {
        Some(c) if c >= 0.9 => (format!("{}%", (c * 100.0).round() as u32), t.ok),
        Some(c) if c >= 0.7 => (format!("{}%", (c * 100.0).round() as u32), t.warn),
        Some(c) => (format!("{}%", (c * 100.0).round() as u32), t.mute),
        None => ("Keyword".to_owned(), t.mute),
    };
    let when = if on_air {
        text("On air").font(ty::META_STRONG).color(t.live_text)
    } else {
        text(ago(s.feeds.now, d.at)).font(ty::META).color(t.mute)
    };
    let verse = s
        .services
        .bible
        .text(&s.core.primary, p.first())
        .map(|v| v.to_string())
        .unwrap_or_default();
    let prefix = if section == Section::Direct {
        "direct"
    } else {
        "paraphrase"
    };
    let source = if section == Section::Direct {
        "Direct"
    } else {
        "Paraphrase"
    };

    let actions = || {
        row()
            .gap(6.0)
            .child(
                button(
                    Some("Present"),
                    Some(&icons::PLAY),
                    Variant::Primary,
                    Size::Small,
                )
                .key(format!("{prefix}-{id}-present"))
                .help("Show on screen")
                .on_press(move |s: &mut AppState| present(s, p)),
            )
            .child(
                button(
                    Some("Queue"),
                    Some(&icons::PLUS),
                    Variant::Neutral,
                    Size::Small,
                )
                .key(format!("{prefix}-{id}-queue"))
                .help("Add to the Queue")
                .on_press(move |s: &mut AppState| queue_passage(s, p, source)),
            )
    };
    // Older items: compact icon actions over the time, so nothing moves (UI-49, DS-15).
    let hover_actions = || {
        row()
            .gap(2.0)
            .mr(-4.0)
            .child(
                button(None, Some(&icons::PLAY), Variant::Quiet, Size::Small)
                    .key(format!("{prefix}-{id}-present"))
                    .label("Show on screen")
                    .help("Show on screen")
                    .on_press(move |s: &mut AppState| present(s, p)),
            )
            .child(
                button(None, Some(&icons::PLUS), Variant::Quiet, Size::Small)
                    .key(format!("{prefix}-{id}-queue"))
                    .label("Add to the Queue")
                    .help("Add to the Queue")
                    .on_press(move |s: &mut AppState| queue_passage(s, p, source)),
            )
            .child(
                button(None, Some(&icons::X), Variant::Quiet, Size::Small)
                    .key(format!("{prefix}-{id}-dismiss"))
                    .label("Dismiss")
                    .help("Dismiss")
                    .on_press(move |s: &mut AppState| s.feeds.dismiss(section, id)),
            )
    };

    let hovered = s.ui.hovered.as_deref() == Some(&format!("{prefix}-{id}"));
    let mut head = row()
        .items_center()
        .gap(7.0)
        .child(text(pct).font(ty::CONFIDENCE).color(pct_c))
        .child(
            text(s.label(p))
                .font(ty::DETECTION_REF)
                .color(t.ink)
                .truncate(),
        )
        .child(grow())
        .child(when.opacity(if hovered && !newest { 0.0 } else { 1.0 }));
    // Older items reveal their actions over the time on hover, so nothing moves (DS-15).
    if hovered && !newest {
        head = head.child(
            row()
                .absolute(0.0, -5.0)
                .w_full()
                .justify_end()
                .child(hover_actions()),
        );
    }
    let mut c = col()
        .key(format!("{prefix}-{id}"))
        .role("listitem")
        .label(s.label(p))
        .gap(3.0)
        .py(sp::ROW_PAD_Y)
        .px(sp::S2)
        .radius(r::MD)
        .hover_group()
        .child(head)
        .child(
            text(verse)
                .font(ty::SCRIPTURE_DETECTION)
                .color(t.soft)
                .wrap()
                .max_lines(2),
        );
    if let Some(heard) = &d.heard {
        c = c.child(
            text(format!("Heard \u{201c}{heard}\u{201d}"))
                .font(ty::META)
                .color(t.mute)
                .truncate(),
        );
    }
    if newest {
        c = c.child(actions().mt(6.0));
    }
    c = if on_air {
        c.fill(t.live_tint)
    } else if newest {
        c.fill(t.sel)
    } else {
        c.hover_fill(t.zone2)
    };
    let hover_key = format!("{prefix}-{id}");
    c.on_press(move |s: &mut AppState| pick(s, p))
        .on_double_press(move |s: &mut AppState| present(s, p))
        .on_hover_change(move |s: &mut AppState, on: bool, _: &mut rune::Tx| {
            super::set_hover(s, &hover_key, on)
        })
}
