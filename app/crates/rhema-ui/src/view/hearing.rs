//! Column 1: Live transcript with the listening bar (UI-33–39) and the Queue (UI-40–47).

use rhema_core::{Action, OperatorVia, QueueOrigin};
use rune::{El, InlineBox, ScrollSpec, Span, col, el, rich, row, text};

use super::widgets::{Size, Variant, button, dot, grow, header_sub, zone, zone_header};
use crate::feeds::{Listen, TranscriptLine, ago, clock};
use crate::keymap;
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, dispatch, icons, pick, present};

pub fn transcript(s: &AppState, col_h: f32) -> El {
    let t = &*NAVE;
    let f = &s.feeds;
    let sub = match f.latency_ms {
        Some(ms) if f.listen.is_running() => format!("{} · {ms} ms", f.provider),
        _ => f.provider.clone(),
    };
    let header = zone_header("Live transcript", None)
        .child(grow())
        .child(header_sub(sub))
        .child(
            button(None, Some(&icons::POP), Variant::Quiet, Size::Small)
                .key("transcript-pop")
                .label("Open transcript in its own window")
                .help("Open transcript in its own window")
                .on_press(|s: &mut AppState| s.toast("The transcript window is not built yet")),
        );

    let body = if f.transcript.is_empty() && f.partial.is_none() {
        let msg = match &f.listen {
            Listen::Error(why) => why.clone(),
            _ => "Rhema listens to the preacher and marks every Bible reference it hears. Press Start or S to begin.".to_owned(),
        };
        col()
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S2 + sp::S2)
            .justify_center()
            .child(text(msg).font(ty::BASE).color(t.mute).wrap())
    } else {
        let mut lines: Vec<El> = f.transcript.iter().map(|l| line(l, false)).collect();
        if let Some(p) = &f.partial {
            lines.push(line(p, true));
        }
        col()
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S2)
            .clip_fade(0.0, 96.0, 0.0, 0.0)
            .child(
                col()
                    .key("transcript-scroll")
                    .grow(1.0)
                    .min_h(0.0)
                    .px(sp::S2)
                    .scroll(ScrollSpec::stick_bottom())
                    .child(
                        col()
                            .gap(10.0)
                            .justify_end()
                            .min_h_frac(1.0)
                            .children(lines),
                    ),
            )
    };

    zone("transcript")
        .flex_basis(0.0)
        .grow(0.48)
        .min_h(180.0_f32.min(col_h * 0.3))
        .child(header)
        .child(body)
        .child(listening_bar(s))
}

/// One transcript line; detected phrases carry the `mark` tint (UI-35).
fn line(l: &TranscriptLine, partial: bool) -> El {
    let t = &*NAVE;
    let spans: Vec<Span> = l
        .marks
        .iter()
        .map(|m| Span {
            bg: Some(t.mark),
            bg_pad: 3.0,
            color: Some(t.ink),
            ..Span::new(m.start, m.end)
        })
        .collect();
    if partial {
        // The accent caret, inline after the partial line (a space keeps it off the last mark).
        let content = format!("{} ", l.text);
        let at = content.len();
        let caret = el().w(2.0).h(15.0).fill(t.accent);
        rich(content, spans)
            .font(ty::TRANSCRIPT)
            .color(t.ink)
            .inline(
                at,
                InlineBox::new(2.0, 15.0)
                    .baseline(12.0)
                    .keep_with_prev(true),
                caret,
            )
    } else {
        rich(l.text.clone(), spans)
            .font(ty::TRANSCRIPT)
            .color(t.soft)
    }
}

fn listening_bar(s: &AppState) -> El {
    let t = &*NAVE;
    let f = &s.feeds;
    let (dot_c, word, time, running) = match &f.listen {
        Listen::Idle => (t.mute, "Not listening".to_owned(), None, false),
        Listen::Connecting => (t.warn, "Connecting…".to_owned(), None, true),
        Listen::Listening { since } => (
            t.ok,
            "Listening".to_owned(),
            Some(clock(f.now - since)),
            true,
        ),
        Listen::QuietMic { since } => (
            t.warn,
            "Mic is very quiet".to_owned(),
            Some(clock(f.now - since)),
            true,
        ),
        Listen::Reconnecting { since } => (
            t.warn,
            "Reconnecting…".to_owned(),
            Some(clock(f.now - since)),
            true,
        ),
        Listen::Error(_) => (t.live_text, "Not transcribing".to_owned(), None, false),
        Listen::Stopped { secs } => (t.mute, format!("Stopped · {}", clock(*secs)), None, false),
    };
    let listening = matches!(f.listen, Listen::Listening { .. });
    let meter = row()
        .gap(2.0)
        .h(14.0)
        .items_end()
        .children(f.level.iter().map(|&v| {
            let on = listening && v > 0.05;
            el().w(3.0)
                .h(if on {
                    (v * 14.0).clamp(3.0, 14.0)
                } else {
                    14.0
                })
                .radius(1.0)
                .fill(if on { t.ok } else { t.meter_off })
        }));
    let action = if running {
        button(
            Some("Stop"),
            Some(&icons::STOP),
            Variant::Quiet,
            Size::Small,
        )
    } else if matches!(f.listen, Listen::Error(_)) {
        button(Some("Retry"), None, Variant::Neutral, Size::Small)
    } else {
        button(
            Some("Start"),
            Some(&icons::MIC),
            Variant::Primary,
            Size::Small,
        )
    }
    .key("listen-toggle")
    .help(keymap::tip(
        if running {
            "Stop listening"
        } else {
            "Start listening"
        },
        "S",
    ))
    .on_press(|s: &mut AppState| keymap::toggle_listening(s));
    let mut bar = row()
        .key("listening-bar")
        .role("status")
        .h(sp::LISTEN_BAR)
        .mx(sp::S2)
        .mb(sp::S2)
        .pl(sp::S2)
        .pr(6.0)
        .radius(r::MD)
        .fill(t.well)
        .items_center()
        .gap(10.0)
        .child(dot(8.0, dot_c))
        .child(text(word).font(ty::BASE_STRONG).color(t.ink));
    if running {
        bar = bar.child(meter);
    }
    if let Some(time) = time {
        bar = bar.child(text(time).font(ty::META).color(t.mute));
    }
    bar.child(grow()).child(action)
}

pub fn queue(s: &AppState, col_h: f32) -> El {
    let t = &*NAVE;
    let q = &s.core.queue;
    let mut header = zone_header("Queue", Some(q.len())).child(grow());
    if !q.is_empty() {
        header = header.child(
            button(Some("Clear all"), None, Variant::Quiet, Size::Small)
                .key("queue-clear")
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::QueueClear, OperatorVia::Ui);
                }),
        );
    }
    let body = if q.is_empty() {
        col().px(sp::S4).pt(sp::S1).child(
            text("Line up verses to show later. Press Q on any verse, or Queue on a detection.")
                .font(ty::BASE)
                .color(t.mute)
                .wrap(),
        )
    } else {
        let live = s.core.live_passage();
        let rows = q.iter().map(|item| {
            let p = item.passage;
            let id = item.id;
            let on_air = live.is_some_and(|l| l.same_as(&p)) && s.core.on_air;
            let staged = s.core.preview == Some(p);
            let meta = match (s.feeds.queue_meta.get(&id), on_air) {
                (_, true) => text("On air").font(ty::META_STRONG).color(t.live_text),
                (Some(m), false) => text(format!(
                    "{} · added {}",
                    m.source,
                    ago_words(s.feeds.now, m.at)
                ))
                .font(ty::META)
                .color(t.mute),
                (None, false) => text(match item.origin {
                    QueueOrigin::Manual => "Added by you",
                    QueueOrigin::Direct => "Direct",
                    QueueOrigin::Paraphrase => "Paraphrase",
                })
                .font(ty::META)
                .color(t.mute),
            };
            let mut r = row()
                .key(format!("queue-{id}"))
                .role("listitem")
                .py(sp::ROW_PAD_Y)
                .px(sp::S2)
                .radius(r::MD)
                .items_center()
                .hover_fill(t.zone2)
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text(s.label(p)).font(ty::BASE_STRONG).color(t.ink))
                        .child(meta),
                )
                .child(
                    row()
                        .gap(2.0)
                        .mr(-4.0)
                        .opacity(0.75)
                        .child(
                            button(None, Some(&icons::PLAY), Variant::Quiet, Size::Small)
                                .key(format!("queue-{id}-play"))
                                .label("Show on screen")
                                .help("Show on screen")
                                .on_press(move |s: &mut AppState| present(s, p)),
                        )
                        .child(
                            button(None, Some(&icons::X), Variant::Quiet, Size::Small)
                                .key(format!("queue-{id}-remove"))
                                .label("Remove")
                                .help("Remove (Delete)")
                                .on_press(move |s: &mut AppState| {
                                    dispatch(s, Action::QueueRemove(id), OperatorVia::Ui);
                                }),
                        ),
                )
                .on_press(move |s: &mut AppState| pick(s, p))
                .on_double_press(move |s: &mut AppState| present(s, p));
            if staged {
                r = r.fill(t.sel);
            }
            r
        });
        col()
            .key("queue-list")
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S2)
            .pb(sp::S2)
            .scroll(ScrollSpec::default())
            .children(rows)
    };
    zone("queue")
        .flex_basis(0.0)
        .grow(0.52)
        .min_h((col_h * 0.2).min(160.0))
        .child(header)
        .child(body)
}

/// "2 min ago", "just now".
fn ago_words(now: f64, at: f64) -> String {
    match ago(now, at).as_str() {
        "now" => "just now".to_owned(),
        other => format!("{other} ago"),
    }
}
