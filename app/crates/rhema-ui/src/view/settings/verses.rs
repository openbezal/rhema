//! Verses: what Rhema shows by itself, how clicking and Clear behave, and the two translations.

use rhema_core::{Action, ClearMode, OperatorVia, TranslationCode};
use rune::{El, col, row, text};

use super::super::widgets::{zone, zone_header};
use super::parts::{Number, body, code_choice, half, note, segments, setting, sliding, toggle};
use crate::settings::{self, KEPT, KEPT_ID, KEPT_SECS, KEPT_SECS_ID, THRESHOLD_ID};
use crate::theme::{NAVE, sp, ty};
use crate::{AppState, dispatch};

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let w = half(room);
    row()
        .gap(sp::S2)
        .child(
            col()
                .w(w)
                .h(hgt)
                .gap(sp::S2)
                .min_h(0.0)
                .child(detection(s))
                .child(screen(s).grow(1.0)),
        )
        .child(translations(s, w).w(w).h(hgt))
}

fn detection(s: &AppState) -> El {
    let limits = s.core.feeds.limits;
    let sure = f32::from(s.core.detect_threshold) / 10.0;
    let shown = if s.core.detect_threshold.is_multiple_of(10) {
        format!("{sure:.0}%")
    } else {
        format!("{sure:.1}%")
    };
    zone("settings-detection").child(zone_header("Detection", None)).child(
        col()
            .px(sp::S4)
            .pb(sp::S4)
            .gap(sp::S5)
            .child(toggle(
                "auto-setting",
                "Show references by themselves",
                "The same as Auto on the desk: what Rhema hears goes on screen.",
                s.core.auto,
                |s, on| {
                    dispatch(s, Action::AutoSet(on), OperatorVia::Ui);
                },
            ))
            .child(sliding(
                s,
                "Higher shows fewer wrong verses by themselves, and misses more.",
                Number { id: THRESHOLD_ID, name: "How sure Rhema must be", value: sure, min: 50.0, max: 100.0, shown },
            ))
            .child(sliding(
                s,
                "The most paraphrases the desk lists. The ones heard longest ago make room for new ones.",
                Number {
                    id: KEPT_ID,
                    name: "Paraphrases listed",
                    value: limits.capacity as f32,
                    min: KEPT.0 as f32,
                    max: KEPT.1 as f32,
                    shown: limits.capacity.to_string(),
                },
            ))
            .child(sliding(
                s,
                "How long a paraphrase stays in the list after it was last heard.",
                Number {
                    id: KEPT_SECS_ID,
                    name: "Keep paraphrases for",
                    value: limits.retain_ms as f32 / 1000.0,
                    min: KEPT_SECS.0 as f32,
                    max: KEPT_SECS.1 as f32,
                    shown: format!("{} s", limits.retain_ms / 1000),
                },
            )),
    )
}

fn screen(s: &AppState) -> El {
    let modes = [
        (ClearMode::Transparent, "See-through"),
        (ClearMode::Background, "Theme background"),
        (ClearMode::Black, "Black"),
    ];
    zone("settings-onscreen").child(zone_header("On screen", None)).child(
        body("onscreen")
            .child(toggle(
                "one-click",
                "One click puts a verse on screen",
                "When off, a click puts it in Preview first and a double click puts it on screen.",
                s.ui.one_click_live,
                settings::set_one_click,
            ))
            .child(
                col()
                    .gap(sp::S2)
                    .child(setting(
                        "Clear leaves",
                        "See-through outputs show what is behind them, and a projector the theme’s background. \
                         Used from the next Clear.",
                        col(),
                    ))
                    .child(row().child(segments("clear-mode", s.core.clear_mode, &modes, |s, m| {
                        dispatch(s, Action::ClearModeSet(m), OperatorVia::Ui);
                    }))),
            ),
    )
}

fn translations(s: &AppState, w: f32) -> El {
    let t = &*NAVE;
    let all = s.bible().translations();
    let col_w = ((w - 2.0 * sp::S4 - sp::S5) / 2.0).floor();
    let title = |c: &TranslationCode| s.bible().about(c).map(|a| a.title).unwrap_or_default();
    let head = |name: &str| {
        text(name.to_owned())
            .font(ty::META_STRONG)
            .color(t.mute)
            .role("heading")
    };
    let line = |list: &str, c: &TranslationCode, on: bool| {
        code_choice(format!("{list}-{c}"), c.as_str(), &title(c), on)
    };
    let first = all.iter().map(|c| {
        let code = c.clone();
        line("main", c, s.core.primary == *c).on_press(move |s: &mut AppState| {
            dispatch(s, Action::TranslationSet(code.clone()), OperatorVia::Ui);
        })
    });
    let none = code_choice(
        "second-none".into(),
        "None",
        "One translation on screen",
        s.core.secondary.is_none(),
    )
    .on_press(|s: &mut AppState| {
        dispatch(s, Action::SecondarySet(None), OperatorVia::Ui);
    });
    let second = all.iter().filter(|c| **c != s.core.primary).map(|c| {
        let code = c.clone();
        line("second", c, s.core.secondary.as_ref() == Some(c)).on_press(move |s: &mut AppState| {
            dispatch(s, Action::SecondarySet(Some(code.clone())), OperatorVia::Ui);
        })
    });
    // Each list's rows reach 10 px past its column, so their text lines up with its title.
    let list = |rows: Vec<El>| col().role("radiogroup").mx(-10.0).gap(2.0).children(rows);
    zone("settings-translations")
        .child(zone_header("Translations", Some(all.len())))
        .child(
            body("translations")
                .child(
                    row()
                        .gap(sp::S5)
                        .child(
                            col()
                                .w(col_w)
                                .gap(sp::S2)
                                .child(head("Main"))
                                .child(list(first.collect())),
                        )
                        .child(
                            col()
                                .w(col_w)
                                .gap(sp::S2)
                                .child(head("Second"))
                                .child(list(std::iter::once(none).chain(second).collect())),
                        ),
                )
                .child(note(
                    "A change shows at once, also for the verse that is on screen now.",
                )),
        )
}
