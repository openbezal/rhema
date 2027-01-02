//! Banners and dialogs about saved data: unreadable settings (DATA-52), a journal that cannot be
//! written (STT-64), the import from the old app (DATA-70), Recovery (STT-63) and New session
//! (STT-65).

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};

use super::widgets::{Size, Variant, button, disabled, dot, grow};
use crate::data::{self, DataRequest, Dialog, NewSession, SessionCounts, SessionFormat, SummaryKind, SummaryLine};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

/// Height one banner takes from the columns, its gap included.
pub const BANNER: f32 = 44.0 + sp::S2;
const WIDTH: f32 = 460.0;

pub fn banners(s: &AppState) -> Vec<El> {
    let mut out = Vec::new();
    if s.ui.data.unreadable.is_some() {
        out.push(
            banner("settings-unreadable", "Your settings could not be read. Changes are not being saved.")
                .child(small("open-data-folder", "Open data folder").on_press(|s: &mut AppState, tx: &mut Tx| {
                    if let Some(dir) = s.ui.data.unreadable.clone()
                        && tx.open_path(dir).is_err()
                    {
                        s.toast("The folder could not be opened");
                    }
                }))
                .child(
                    small("export-readable", "Export what I can")
                        .on_press(|_: &mut AppState, tx: &mut Tx| data::save_readable(tx)),
                )
                .child(small("reset-settings", "Reset settings…").on_press(|s: &mut AppState| data::open_reset(s))),
        );
    }
    if let Some(why) = &s.ui.data.not_saving {
        out.push(
            banner("not-saving", &format!("Transcript is not being saved: {why}")).child(
                small("export-now", "Export now")
                    .on_press(|s: &mut AppState| data::ask(s, DataRequest::CaptureSession)),
            ),
        );
    }
    out.into_iter().map(|b| col().px(sp::S2).pb(sp::S2).child(b)).collect()
}

fn banner(key: &str, msg: &str) -> El {
    let t = &*NAVE;
    row()
        .key(key.to_owned())
        .role("alert")
        .label(msg.to_owned())
        .h(BANNER - sp::S2)
        .pl(sp::S4)
        .pr(6.0)
        .gap(sp::S2)
        .radius(r::MD)
        .fill(t.zone)
        .items_center()
        .child(dot(8.0, t.warn))
        .child(text(msg.to_owned()).font(ty::BASE_MEDIUM).color(t.ink).truncate().min_w(0.0))
        .child(grow())
}

fn small(key: &str, label: &str) -> El {
    button(Some(label), None, Variant::Neutral, Size::Small).key(key.to_owned())
}

fn regular(key: &str, label: &str, variant: Variant) -> El {
    button(Some(label), None, variant, Size::Regular).key(key.to_owned())
}

pub fn dialog(s: &AppState, d: &Dialog, hgt: f32) -> El {
    let card = match d {
        Dialog::Import {
            has_key,
            move_key,
            later,
        } => import(*has_key, *move_key, *later),
        Dialog::ImportSummary(lines) => summary(lines, hgt),
        Dialog::ChooseTranslation { reason, import } => translations(s, reason, import.is_some(), hgt),
        Dialog::Recovery(c) => recovery(c),
        Dialog::NewSession(n) => new_session(s, n),
        Dialog::ResetSettings => reset(s.ui.data.unreadable.is_some()),
    };
    col()
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(NAVE.scrim)
        .items_center()
        .justify_center()
        .child(card)
}

fn card(title: &str) -> El {
    let t = &*NAVE;
    col()
        .key("data-dialog")
        .role("dialog")
        .label(title.to_owned())
        .modal_trap()
        .w(WIDTH)
        .padding(sp::S5)
        .gap(sp::S4)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(text(title.to_owned()).font(ty::ZONE_TITLE).color(t.ink).role("heading").wrap())
}

fn para(s: impl Into<String>) -> El {
    text(s.into()).font(ty::BASE).color(NAVE.soft).wrap()
}

fn buttons(items: impl IntoIterator<Item = El>) -> El {
    row().key("data-dialog-buttons").gap(sp::S2).child(grow()).children(items)
}

fn import(has_key: bool, move_key: bool, later: bool) -> El {
    let t = &*NAVE;
    let about = if later {
        "Detection, microphone and translation settings from the version you used before replace the ones here. Your \
         themes stay. The old settings are only read, never changed."
    } else {
        "Rhema found settings from the version you used before. They are only read, never changed."
    };
    let mut c = card("Bring your settings from the previous Rhema?").child(para(about));
    if has_key {
        let mut tick = el().size(18.0, 18.0).radius(5.0);
        tick = if move_key {
            tick.fill(t.accent).items_center().justify_center().child(icon(&icons::CHECK, 14.0).color(t.accent_ink))
        } else {
            tick.border(1.5, t.mute)
        };
        c = c.child(
            row()
                .key("move-key")
                .role("checkbox")
                .label("Move my Deepgram key")
                .checked(move_key)
                .focusable(true)
                .gap(10.0)
                .items_center()
                .on_press(|s: &mut AppState| s.ui.data.toggle_move_key())
                .child(tick)
                .child(
                    col()
                        .grow(1.0)
                        .gap(2.0)
                        .child(text("Move my Deepgram key").font(ty::BASE_MEDIUM).color(t.ink))
                        .child(
                            text("It goes into this computer’s password store.").font(ty::META).color(t.mute).wrap(),
                        ),
                ),
        );
    }
    c.child(buttons([
        regular(
            "import-fresh",
            if later { "Cancel" } else { "Start fresh" },
            Variant::Quiet,
        )
        .on_press(|s: &mut AppState| data::answer(s, DataRequest::StartFresh)),
        regular("import-ok", "Import settings", Variant::Primary).on_press(
            move |s: &mut AppState| data::answer(s, DataRequest::ImportOldApp { move_key }),
        ),
    ]))
}

fn summary(lines: &[SummaryLine], hgt: f32) -> El {
    let t = &*NAVE;
    let mut list = col().key("import-summary").gap(sp::S4).max_h(hgt * 0.55).min_h(0.0).scroll(ScrollSpec::default());
    for (kind, title) in [
        (SummaryKind::Check, "Check these"),
        (SummaryKind::Changed, "Changed"),
        (SummaryKind::Kept, "Brought over"),
        (SummaryKind::Skipped, "Not brought over"),
    ] {
        let of_kind: Vec<_> = lines.iter().filter(|l| l.kind == kind).collect();
        if of_kind.is_empty() {
            continue;
        }
        list = list.child(
            col().gap(6.0).child(text(title).font(ty::META_STRONG).color(t.mute)).children(of_kind.into_iter().map(
                |l| {
                    row()
                        .gap(sp::S3)
                        .child(text(l.what.clone()).font(ty::BASE_MEDIUM).color(t.ink).w(150.0).wrap())
                        .child(text(l.note.clone()).font(ty::BASE).color(t.soft).grow(1.0).min_w(0.0).wrap())
                },
            )),
        );
    }
    card("Settings imported").child(list).child(buttons([regular("summary-ok", "Done", Variant::Primary)
        .on_press(|s: &mut AppState| data::dismiss(s))]))
}

fn translations(s: &AppState, reason: &str, cancellable: bool, hgt: f32) -> El {
    let t = &*NAVE;
    let rows = s.bible().translations().into_iter().map(|code| {
        row()
            .key(format!("choose-{code}"))
            .role("button")
            .label(code.to_string())
            .focusable(true)
            .h(h::BUTTON)
            .px(sp::S3)
            .radius(r::MD)
            .items_center()
            .hover_fill(t.hover)
            .child(text(code.to_string()).font(ty::BASE_MEDIUM).color(t.ink))
            .on_press(move |s: &mut AppState| data::choose_translation(s, code.clone()))
    });
    let list = col()
        .key("choose-translation")
        .padding(sp::S1)
        .radius(r::MD)
        .fill(t.well)
        .max_h(hgt * 0.5)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .children(rows);
    let mut c = card("Choose your Bible translation").child(para(reason)).child(list);
    if cancellable {
        c = c.child(buttons([
            regular("choose-cancel", "Cancel", Variant::Neutral).on_press(|s: &mut AppState| data::dismiss(s)),
        ]));
    }
    c
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn counts(c: &SessionCounts) -> El {
    let t = &*NAVE;
    let line = |label: &str, n: usize| {
        row()
            .child(text(label.to_owned()).font(ty::BASE).color(t.soft))
            .child(grow())
            .child(text(n.to_string()).font(ty::BASE_MEDIUM).color(t.ink))
    };
    let mut list = col()
        .key("session-counts")
        .px(sp::S3)
        .py(10.0)
        .gap(6.0)
        .radius(r::MD)
        .fill(t.well)
        .child(line("Transcript lines", c.transcript))
        .child(line("Queued verses", c.queue))
        .child(line("Direct references", c.direct))
        .child(line("Paraphrases", c.paraphrases));
    if c.unreadable > 0 {
        list = list.child(
            text(format!("{} could not be read and will be left out", counted(c.unreadable, "entry", "entries")))
                .font(ty::BASE)
                .color(t.warn)
                .wrap(),
        );
    }
    list
}

fn recovery(c: &SessionCounts) -> El {
    card("Continue the last session?")
        .child(para(format!("From {}. Nothing goes on screen until you show it.", data::when(c.started_ms, unix_ms()))))
        .child(counts(c))
        .child(buttons([
            regular("recovery-new", "Review and start new", Variant::Quiet)
                .on_press(|s: &mut AppState| data::ask(s, DataRequest::ReviewRecovered)),
            regular("recovery-continue", "Continue session", Variant::Primary)
                .on_press(|s: &mut AppState| data::answer(s, DataRequest::ContinueSession)),
        ]))
}

fn new_session(s: &AppState, n: &NewSession) -> El {
    let t = &*NAVE;
    let blocker = data::new_session_blocker(s).filter(|_| !n.recovered);
    let what = if n.recovered {
        "The last session will be closed and a new one started. A copy stays on this computer."
    } else {
        "This clears everything below, along with Preview, the verse held for the screen, unfinished \
         transcript text, dismissed detections and the reading position. Settings, themes and outputs stay. \
         A copy of the session stays on this computer."
    };
    let save = |key: &str, label: &str, format: SessionFormat| {
        let name = n.counts.file_name.clone();
        let glyph = n.saved.contains(&format).then_some(&icons::CHECK);
        button(Some(label), glyph, Variant::Neutral, Size::Small)
            .key(key.to_owned())
            .on_press(move |_: &mut AppState, tx: &mut Tx| data::save_session(tx, &name, format))
    };
    let mut c = card("Start a new session?").child(para(what)).child(counts(&n.counts)).child(
        row()
            .gap(sp::S2)
            .child(save("save-session-text", "Save transcript…", SessionFormat::Text))
            .child(save("save-session-full", "Save full session…", SessionFormat::Full)),
    );
    let note = if let Some(why) = &n.error {
        Some(format!("Nothing was cleared: {why}"))
    } else if let Some(why) = blocker {
        Some(why.to_owned())
    } else if n.changed {
        Some("The session changed while this was open. Check it again.".to_owned())
    } else {
        None
    };
    if let Some(note) = note {
        c = c.child(text(note).font(ty::BASE_MEDIUM).color(t.warn).wrap().key("new-session-note"));
    }
    let mut ok = regular("new-session-ok", "Start new session", Variant::Primary)
        .on_press(|s: &mut AppState| data::commit_new_session(s));
    if blocker.is_some() || n.busy {
        ok = disabled(ok);
    }
    let back = if n.recovered { "Back" } else { "Cancel" };
    c.child(buttons([
        regular("new-session-cancel", back, Variant::Quiet).on_press(|s: &mut AppState| data::dismiss(s)),
        ok,
    ]))
}

fn reset(unreadable: bool) -> El {
    card("Reset your settings?")
        .child(para(if unreadable {
            "Rhema starts a new settings file from what is on the desk now. The unreadable file is renamed and kept \
             in the same folder."
        } else {
            "Listening, detection, display and remote control go back to how they started. Your translations, \
             themes, sessions and Deepgram key stay."
        }))
        .child(buttons([
            regular("reset-cancel", "Cancel", Variant::Quiet).on_press(|s: &mut AppState| data::dismiss(s)),
            regular("reset-ok", "Reset settings", Variant::Primary)
                .on_press(|s: &mut AppState| data::answer(s, DataRequest::ResetProfile)),
        ]))
}
