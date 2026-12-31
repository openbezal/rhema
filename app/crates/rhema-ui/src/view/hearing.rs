//! Column 1: Live transcript with the listening bar (UI-33–39) and the Queue (UI-40–47).

use rhema_core::{Action, OperatorVia, QueueOrigin, Segment};
use rune::{El, InlineBox, ScrollSpec, Span, col, el, rich, row, text};

use super::widgets::{Size, Variant, button, dot, grow, header_sub, zone, zone_header};
use crate::keymap;
use crate::listening::{Bar, METER_H, Mark, Mic, Note, ago, clock, since};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, dispatch, icons, pick, present, settings, toggle_listening};

/// Below this column width the listening bar and header leave out what can be spared.
const NARROW: f32 = 300.0;

pub fn transcript(s: &AppState, width: f32, col_h: f32) -> El {
    let f = &s.listening;
    let sub = match f.latency_ms {
        Some(ms) if f.bar.is_running() && width >= NARROW => format!("{} · {ms} ms", f.provider),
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
    let hint = "Rhema listens to the preacher and marks every Bible reference it hears. Press Start or S to begin.";
    panel(s, header, hint, width).min_h(180.0_f32.min(col_h * 0.3))
}

/// The words heard, what is wrong, and the listening bar. `hint` stands there before anything is heard.
pub fn panel(s: &AppState, header: El, hint: &str, width: f32) -> El {
    let t = &*NAVE;
    let f = &s.listening;
    let heard = &s.core.feeds.transcript;
    let empty = heard.finals.is_empty() && heard.partial.is_none();
    let body = if empty {
        let msg = match (&f.bar, &s.core.listen_blocked) {
            (Bar::Error(why), _) => why.clone(),
            (bar, Some(why)) if !bar.is_running() => why.clone(),
            _ => hint.to_owned(),
        };
        col()
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S2 + sp::S2)
            .justify_center()
            .child(text(msg).font(ty::BASE).color(t.mute).wrap())
    } else {
        let marks = |seg: &Segment| f.marks.get(&seg.utterance).map_or(&[][..], Vec::as_slice);
        let finals = heard.finals.iter().map(|l| line(l, marks(l), false));
        let partial = heard.partial.iter().map(|l| line(l, marks(l), true));
        let lines: Vec<El> = finals.chain(partial).collect();
        col()
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S2)
            .pb(sp::S2)
            .clip_fade(0.0, 40.0, 0.0, 0.0)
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
        .grow(1.0)
        .child(header)
        .child(body)
        .child(notes(s, empty))
        .child(listening_bar(s, width))
}

/// One transcript line; detected phrases carry the `mark` tint (UI-35).
fn line(l: &Segment, marks: &[Mark], partial: bool) -> El {
    let t = &*NAVE;
    let spans: Vec<Span> = marks
        .iter()
        .filter(|m| l.text.get(m.start..m.end).is_some())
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
        rich(l.text.to_string(), spans)
            .font(ty::TRANSCRIPT)
            .color(t.soft)
    }
}

/// What is wrong and what to do about it, just above the listening bar (UI-37). The reason
/// listening stopped is in the body while there is no transcript.
fn notes(s: &AppState, empty: bool) -> El {
    let t = &*NAVE;
    let f = &s.listening;
    let stopped = match &f.bar {
        Bar::Error(why) if !empty => Some(why),
        _ => None,
    };
    if stopped.is_none() && f.notes.is_empty() {
        return col();
    }
    let lines = stopped.map(|w| (Note::Connection, w)).into_iter().chain(f.notes.iter().map(|(k, w)| (*k, w)));
    col().px(sp::S4).gap(sp::S1).pt(sp::S2).pb(sp::S2).children(lines.map(|(kind, why)| {
        text(why.clone())
            .key(format!("listen-note-{kind:?}").to_lowercase())
            .font(ty::META)
            .color(if kind == Note::Switched { t.soft } else { t.warn })
            .wrap()
    }))
}

fn listening_bar(s: &AppState, width: f32) -> El {
    let t = &*NAVE;
    let f = &s.listening;
    let narrow = width < NARROW;
    let (dot_c, word) = match (&f.bar, f.mic) {
        (Bar::Idle, _) => (t.mute, "Not listening".to_owned()),
        (Bar::Connecting, _) => (t.warn, "Connecting…".to_owned()),
        (Bar::Reconnecting { .. }, _) => (t.warn, "Reconnecting…".to_owned()),
        (Bar::Listening { .. }, Mic::Good) => (t.ok, "Listening".to_owned()),
        (Bar::Listening { .. }, Mic::Quiet) => (t.warn, "Mic is very quiet".to_owned()),
        (Bar::Listening { .. }, Mic::Silent) => (t.live_text, "No sound from mic".to_owned()),
        (Bar::Listening { .. }, Mic::Lost) => (t.warn, "Mic stopped".to_owned()),
        (Bar::Error(_), _) => (t.live_text, "Not transcribing".to_owned()),
        (Bar::Stopped { ms }, _) => (t.mute, format!("Stopped · {}", clock(*ms))),
    };
    let running = f.bar.is_running();
    // A long state word leaves no room for the clock in a narrow column.
    let time = f
        .bar
        .since()
        .filter(|_| !narrow || f.mic == Mic::Good)
        .map(|at| clock(since(s.now, at)));
    let meter = row()
        .key("listen-meter")
        .gap(2.0)
        .h(METER_H)
        .children(f.meter.bars.iter().map(|bar| {
            col()
                .w(3.0)
                .h(METER_H)
                .radius(1.0)
                .fill(t.meter_off)
                .justify_end()
                .child(el().w(3.0).radius(1.0).fill(t.ok).live_height(bar))
        }));
    let action = if running {
        let icon = (!narrow).then_some(&icons::STOP);
        button(Some("Stop"), icon, Variant::Quiet, Size::Small)
    } else if matches!(f.bar, Bar::Error(_)) {
        button(Some("Retry"), None, Variant::Neutral, Size::Small)
    } else {
        button(Some("Start"), Some(&icons::MIC), Variant::Primary, Size::Small)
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
    .on_press(|s: &mut AppState| toggle_listening(s, OperatorVia::Ui));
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
        .gap(if narrow { 6.0 } else { 10.0 })
        .child(dot(8.0, dot_c))
        .child(text(word).font(ty::BASE_STRONG).color(t.ink).truncate());
    // Without a working mic there is no level, and a narrow bar needs the room for the words.
    let metered = match f.mic {
        Mic::Good => true,
        Mic::Quiet => !narrow,
        Mic::Silent | Mic::Lost => false,
    };
    if running && metered && !matches!(f.bar, Bar::Reconnecting { .. }) {
        bar = bar.child(meter);
    }
    if let Some(time) = time {
        bar = bar.child(text(time).font(ty::META).color(t.mute));
    }
    // Listening needs something from Settings first (UI-38).
    let action = if s.core.listen_blocked.is_some() && !running {
        button(Some("Open Settings"), None, Variant::Primary, Size::Small)
            .key("listen-settings")
            .on_press(|s: &mut AppState| settings::open(s, settings::Section::Listening))
    } else {
        action
    };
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
            let meta = if on_air {
                text("On air").font(ty::META_STRONG).color(t.live_text)
            } else {
                let origin = match item.origin {
                    QueueOrigin::Manual => "Added by you",
                    QueueOrigin::Direct => "Direct",
                    QueueOrigin::Paraphrase => "Paraphrase",
                };
                let when = match ago(s.now, item.added_at).as_str() {
                    "now" => "just now".to_owned(),
                    other => format!("{other} ago"),
                };
                text(format!("{origin} · {when}"))
                    .font(ty::META)
                    .color(t.mute)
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
                    // Takes what the buttons leave, so they line up from row to row.
                    col()
                        .flex_basis(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(s.label(p)).font(ty::BASE_STRONG).color(t.ink).truncate())
                        .child(meta.truncate()),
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
        .grow(1.0)
        .min_h((col_h * 0.2).min(160.0))
        .child(header)
        .child(body)
}
