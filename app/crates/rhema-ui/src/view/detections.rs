//! Column 2: Direct references and Paraphrases (UI-48–66).

use rhema_core::{Action, Card, CardKind, OperatorVia, QueueOrigin, Score};
use rune::{El, ScrollPos, ScrollSource, ScrollSpec, Tx, col, row, text};

use super::widgets::{Size, Variant, button, grow, switch, zone, zone_header};
use crate::listening::{Bar, ago};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, clear_section, dispatch, freeze, icons, pick, present, queue_passage};

/// The button that brings a held list up to date (UI-55, UI-61).
fn apply_button(key: &'static str, waiting: usize, short: bool, action: Action) -> El {
    let full = format!("Apply updates ({waiting})");
    let short = short.then(|| format!("Apply ({waiting})"));
    button(Some(short.as_ref().unwrap_or(&full)), None, Variant::Neutral, Size::Small)
        .key(key)
        .label(full)
        .help("The list holds still while you use it. Show the new verses now.")
        .on_press(move |s: &mut AppState| {
            dispatch(s, action.clone(), OperatorVia::Ui);
        })
}

pub fn direct(s: &AppState, width: f32) -> El {
    let list = &s.core.feeds.direct;
    let auto = s.core.auto;
    let waiting = s.core.feeds.direct_pending_count();
    // The update button takes room from the title, never from Auto or Clear: those stay put.
    let title = if waiting > 0 && width < 400.0 { "Direct" } else { "Direct references" };
    let count = (width >= 400.0 || (waiting == 0 && width >= 300.0)).then_some(list.len());
    let mut header = zone_header(title, count);
    if waiting > 0 {
        header = header.child(apply_button("direct-apply", waiting, width < 440.0, Action::DirectApply));
    }
    header = header
        .child(grow())
        .child(
            switch("auto", "Auto", auto)
                .help("Show new references on screen without clicking (⇧A)")
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::AutoToggle, OperatorVia::Ui);
                }),
        );
    if !list.is_empty() {
        header = header.child(clear_button("direct-clear", CardKind::Direct));
    }
    let empty = {
        let mut msg = "References the preacher says out loud — like \u{201c}John three sixteen\u{201d} — appear here. Turn on Auto to show them on screen without clicking.".to_owned();
        if !s.listening.bar.is_running() && !matches!(s.listening.bar, Bar::Stopped { .. }) {
            msg.push_str(" Start listening to detect references.");
        }
        msg
    };
    zone("direct")
        .grow(1.0)
        .flex_basis(0.0)
        .child(header)
        .child(items(s, CardKind::Direct, &empty))
        .holds(CardKind::Direct)
}

pub fn paraphrases(s: &AppState, width: f32, col_h: f32) -> El {
    let list = &s.core.feeds.paraphrases;
    let waiting = s.core.feeds.pending_count();
    // Beside the pill a narrow column has no room for the list count, then for the full label.
    let count = (waiting == 0 || width >= 340.0).then_some(list.len());
    let mut header = zone_header("Paraphrases", count).child(grow());
    if waiting > 0 {
        header = header.child(apply_button("paraphrase-apply", waiting, width < 300.0, Action::SuggestionsApply));
    }
    if !list.is_empty() {
        header = header.child(clear_button("paraphrase-clear", CardKind::Paraphrase));
    }
    let empty = "When the preacher quotes or paraphrases scripture without saying the reference, likely verses show up here.";
    zone("paraphrases")
        .h(((col_h - sp::S2) * 0.44).floor())
        .child(header)
        .child(items(s, CardKind::Paraphrase, empty))
        .holds(CardKind::Paraphrase)
}

/// Using the section holds its list still (UI-55, UI-60).
trait Holds {
    fn holds(self, section: CardKind) -> El;
}

impl Holds for El {
    fn holds(self, section: CardKind) -> El {
        self.on_hover_change(move |s: &mut AppState, on: bool, _: &mut Tx| {
            freeze::note(s, section, |a| a.pointer = on)
        })
        .on_focus_within_change(move |s: &mut AppState, on: bool, _: &mut Tx| {
            freeze::note(s, section, |a| a.focus = on)
        })
    }
}

fn clear_button(key: &'static str, section: CardKind) -> El {
    button(Some("Clear"), None, Variant::Quiet, Size::Small)
        .key(key)
        .on_press(move |s: &mut AppState| clear_section(s, section))
}

fn items(s: &AppState, section: CardKind, empty: &str) -> El {
    let t = &*NAVE;
    let list = s.core.feeds.list(section);
    if list.is_empty() {
        return col()
            .px(sp::S4)
            .pt(sp::S1)
            .child(text(empty.to_owned()).font(ty::BASE).color(t.mute).wrap());
    }
    let key = if section == CardKind::Direct {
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
        // Scrolling by hand also holds the list, wherever the pointer is.
        .on_scroll_offset_state(move |s: &mut AppState, at: ScrollPos, tx: &mut Tx| {
            if matches!(at.source, ScrollSource::Direct | ScrollSource::Momentum) {
                freeze::note(s, section, |_| {});
            } else {
                tx.live_only();
            }
        })
}

fn item(s: &AppState, section: CardKind, d: &Card, newest: bool) -> El {
    let t = &*NAVE;
    let p = d.passage;
    let id = d.id;
    let on_air = s.core.on_air && s.core.live_passage().is_some_and(|l| l.same_as(&p));
    let (pct, pct_c) = match d.score {
        Score::Confidence(c) => {
            let color = match c {
                900.. => t.ok,
                700.. => t.warn,
                _ => t.mute,
            };
            (format!("{}%", (c + 5) / 10), color)
        }
        Score::Keyword => ("Keyword".to_owned(), t.mute),
    };
    let when = if on_air {
        text("On air").font(ty::META_STRONG).color(t.live_text)
    } else {
        text(ago(s.now, d.last_at)).font(ty::META).color(t.mute)
    };
    let verse = s
        .services
        .bible
        .text(&s.core.primary, p.first())
        .map(|v| v.to_string())
        .unwrap_or_default();
    let (prefix, origin) = match section {
        CardKind::Direct => ("direct", QueueOrigin::Direct),
        CardKind::Paraphrase => ("paraphrase", QueueOrigin::Paraphrase),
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
                .on_press(move |s: &mut AppState| queue_passage(s, p, origin)),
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
                    .on_press(move |s: &mut AppState| queue_passage(s, p, origin)),
            )
            .child(
                button(None, Some(&icons::X), Variant::Quiet, Size::Small)
                    .key(format!("{prefix}-{id}-dismiss"))
                    .label("Dismiss")
                    .help("Dismiss")
                    .on_press(move |s: &mut AppState| {
                        dispatch(s, Action::DetectionsDismiss(id), OperatorVia::Ui);
                    }),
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
    c.on_pressing_change(move |s: &mut AppState, on: bool, _: &mut Tx| freeze::note(s, section, |a| a.pressing = on))
        .on_press(move |s: &mut AppState| pick(s, p))
        .on_double_press(move |s: &mut AppState| present(s, p))
        .on_hover_change(move |s: &mut AppState, on: bool, _: &mut Tx| {
            super::set_hover(s, &hover_key, on)
        })
}
