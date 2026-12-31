//! Listening: which microphone, how loud it is, and the key for transcription.

use rune::{Align, El, Side, col, el, icon, row, secret_input, text};

use super::super::widgets::{self, Size, Variant, button, disabled, grow, menu, zone, zone_header};
use super::parts::{
    Number, body, choice, choices, group, half, note, segments, setting, sliding, state_line,
    toggle,
};
use crate::settings::{
    self, Channel, GAIN, GAIN_ID, KEY_FIELD, KeyCheck, KeyMode, KeyState, MicChoice, MicInfo,
    MicTest,
};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let w = half(room);
    let page = row().gap(sp::S2).child(microphones(s).w(w).h(hgt)).child(
        col()
            .w(w)
            .h(hgt)
            .gap(sp::S2)
            .min_h(0.0)
            .child(sound(s))
            .child(transcription(s).grow(1.0)),
    );
    if s.ui.settings.languages_open { page.child(language_menu(s, w - 2.0 * sp::S4)) } else { page }
}

fn microphones(s: &AppState) -> El {
    let t = &*NAVE;
    let mine = s.ui.mic.device.as_ref();
    let list = match &s.ui.settings.mics {
        None => vec![note("Looking for microphones…")],
        Some(Err(why)) => vec![state_line(t.warn, why.clone())],
        Some(Ok(found)) => rows(found, mine),
    };
    let mut z = body("mic-list")
        .child(group("Listen with", [choices(list)]))
        .child(toggle(
            "mic-auto-switch",
            "Use another microphone if this one stops",
            "Rhema goes back to yours when it works again.",
            s.ui.mic.auto_switch,
            |s, on| settings::set_mic(s, |m| m.auto_switch = on),
        ));
    if settings::listening(s) {
        z = z.child(state_line(t.warn, "Rhema is listening. A different microphone is used from the next time you press Start."));
    }
    let refresh = button(Some("Look again"), None, Variant::Quiet, Size::Small)
        .key("mics-refresh")
        .on_press(|s: &mut AppState| crate::data::ask(s, crate::data::DataRequest::Microphones));
    zone("settings-mics")
        .child(zone_header("Microphone", None).child(grow()).child(refresh))
        .child(z)
}

fn rows(found: &[MicInfo], mine: Option<&MicChoice>) -> Vec<El> {
    let t = &*NAVE;
    let default = found
        .iter()
        .find(|m| m.is_default)
        .map_or("none connected", |m| m.name.as_str());
    let mut out = vec![
        choice(
            "mic-default".into(),
            "This computer’s choice",
            &format!("now {default}"),
            None,
            mine.is_none(),
        )
        .on_press(|s: &mut AppState| settings::set_mic(s, |m| m.device = None)),
    ];
    // One saved by an earlier version is known by its name only.
    let is_mine = |m: &MicInfo| {
        mine.is_some_and(|c| {
            if c.id.is_empty() {
                c.name == m.name
            } else {
                c.id == m.id
            }
        })
    };
    out.extend(found.iter().map(|m| {
        let pick = MicChoice {
            id: m.id.clone(),
            name: m.name.clone(),
        };
        let channels = match m.channels {
            1 => "1 channel".to_owned(),
            n => format!("{n} channels"),
        };
        choice(
            format!("mic-{}", m.id),
            &m.name,
            &channels,
            None,
            is_mine(m),
        )
        .on_press(move |s: &mut AppState| settings::set_mic(s, |o| o.device = Some(pick.clone())))
    }));
    if let Some(c) = mine.filter(|_| !found.iter().any(is_mine)) {
        let gone = text("Not connected").font(ty::META).color(t.warn);
        out.push(choice("mic-missing".into(), &c.name, "", Some(gone), true));
    }
    out
}

fn sound(s: &AppState) -> El {
    let ui = &s.ui.settings;
    let running = matches!(ui.test, MicTest::Opening | MicTest::On(_));
    let listening = settings::listening(s);
    let mut act = if running {
        button(
            Some("Stop test"),
            Some(&icons::STOP),
            Variant::Neutral,
            Size::Small,
        )
    } else {
        button(
            Some("Test"),
            Some(&icons::MIC),
            Variant::Neutral,
            Size::Small,
        )
    }
    .key("mic-test")
    .on_press(move |s: &mut AppState| settings::test(s, !running));
    if listening {
        act = disabled(act);
    }
    let gain = f32::from(s.ui.mic.gain) / 10.0;
    let shown = match s.ui.mic.gain {
        0 => "0 dB".into(),
        g if g % 10 == 0 => format!("{}{} dB", if g > 0 { "+" } else { "−" }, (g / 10).abs()),
        _ => format!("{}{:.1} dB", if gain > 0.0 { "+" } else { "−" }, gain.abs()),
    };
    let channels = [
        (Channel::Auto, "Automatic"),
        (Channel::Left, "Left"),
        (Channel::Right, "Right"),
        (Channel::Both, "Both"),
    ];
    zone("settings-sound").child(zone_header("Sound", None).child(grow()).child(act)).child(
        col()
            .px(sp::S4)
            .pb(sp::S4)
            .gap(sp::S5)
            .child(level(s))
            .child(sliding(
                s,
                "Turn it up when speech stays in the quiet part, down when it reaches the loud part.",
                Number {
                    id: GAIN_ID,
                    name: "Volume",
                    value: gain,
                    min: f32::from(GAIN.0),
                    max: f32::from(GAIN.1),
                    shown,
                },
            ))
            .child(setting(
                "Channel",
                "For a mixer that sends the pulpit on one side only.",
                segments("mic-channel", s.ui.mic.channel, &channels, |s, c| settings::set_mic(s, |m| m.channel = c)),
            )),
    )
}

/// The wide level, live while testing or listening, and what it is showing.
fn level(s: &AppState) -> El {
    let t = &*NAVE;
    let ui = &s.ui.settings;
    let listening = settings::listening(s);
    let live = if listening {
        &s.listening.meter
    } else {
        &ui.meter
    };
    let on = listening || matches!(ui.test, MicTest::On(_));
    // The parts of the bar: speech should land in the middle one.
    let part =
        |share: f32, c: rune::Color| el().h(4.0).grow(share).flex_basis(0.0).radius(2.0).fill(c);
    let label = |s: &'static str, share: f32| {
        text(s)
            .font(ty::META)
            .color(t.mute)
            .grow(share)
            .flex_basis(0.0)
            .min_w(0.0)
    };
    let bar = el()
        .h(12.0)
        .w_full()
        .radius(4.0)
        .clip_rounded(4.0)
        .fill(t.well)
        .child(
            el().origin(0.0, 0.5).w_full().absolute(0.0, 0.0)
                .h(12.0)
                .fill(t.ok)
                .live_w_frac(&live.level)
                .opacity(if on { 1.0 } else { 0.0 }),
        );
    let (c, says) = match &ui.test {
        _ if listening => (t.ok, "Listening now. This is what Rhema hears.".to_owned()),
        MicTest::On(_) if ui.test_note.is_some() => {
            (t.warn, ui.test_note.clone().unwrap_or_default())
        }
        MicTest::On(name) => (
            t.ok,
            format!("Hearing {name}. Speak as you would in the service."),
        ),
        MicTest::Opening => (t.mute, "Opening the microphone…".into()),
        MicTest::Failed(why) => (t.warn, why.clone()),
        MicTest::Off => (
            t.mute,
            "Press Test and speak. Nothing leaves this computer during a test.".into(),
        ),
    };
    col()
        .key("mic-level")
        .gap(6.0)
        .child(bar)
        .child(
            row()
                .gap(3.0)
                .child(part(0.3, t.meter_off))
                .child(part(0.5, t.ok.alpha(0.5)))
                .child(part(0.2, t.warn.alpha(0.5))),
        )
        .child(
            row()
                .gap(3.0)
                .child(label("Quiet", 0.3))
                .child(label("Good", 0.5))
                .child(label("Loud", 0.2)),
        )
        .child(state_line(c, says).pt(2.0))
}

// ---- transcription --------------------------------------------------------------------------

fn transcription(s: &AppState) -> El {
    let demo = s.ui.data.folder.is_none();
    let card = if demo {
        note("This is a demo, so keys are not kept.")
    } else {
        key(s)
    };
    zone("settings-transcription").child(zone_header("Transcription", None)).child(
        body("transcription")
            .child(group("Language spoken", language(s)))
            .child(group("Deepgram key", [card]))
            .child(note(
                "Deepgram turns speech into text. While Rhema is listening, the microphone’s sound is sent to \
                 Deepgram. When it is not, nothing is sent. You get a key from your account at deepgram.com.",
            )),
    )
}

fn language(s: &AppState) -> Vec<El> {
    let t = &*NAVE;
    let (code, name) = settings::language(s.ui.mic.language);
    let pick = row()
        .key("language")
        .role("button")
        .label(format!("Language spoken: {name}. Choose another"))
        .focusable(true)
        .h(h::BUTTON)
        .px(10.0)
        .gap(sp::S2)
        .radius(r::MD)
        .fill(t.well)
        .hover_fill(t.hover)
        .items_center()
        .child(text(name).font(ty::BASE_MEDIUM).color(t.ink).grow(1.0).min_w(0.0).truncate())
        .child(icon(&icons::DOWN, sp::ICON).color(t.mute))
        .on_press(|s: &mut AppState| s.ui.settings.languages_open = !s.ui.settings.languages_open);
    let mut out = vec![pick];
    if settings::listening(s) {
        out.push(state_line(t.warn, "Rhema is listening. A different language is used from the next time you press Start."));
    }
    if code != "en" {
        out.push(note("Rhema writes the words down and can follow songs. It only finds Bible verses that are said in English."));
    }
    out
}

/// Two columns, so that all of it fits below its button in the smallest window; the mixed one is
/// long and has a line to itself.
fn language_menu(s: &AppState, w: f32) -> El {
    let t = &*NAVE;
    let item = |&(code, name): &(&'static str, &'static str)| {
        widgets::choice(format!("language-{code}"), "menuitemradio", name, None, code == s.ui.mic.language).on_press(move |s: &mut AppState| {
            s.ui.settings.languages_open = false;
            settings::set_mic(s, |m| m.language = code);
        })
    };
    let (mixed, single) = settings::LANGUAGES.split_last().expect("the list is not empty");
    let half = single.len().div_ceil(2);
    let column = |l: &[(&'static str, &'static str)]| col().grow(1.0).flex_basis(0.0).min_w(0.0).gap(2.0).children(l.iter().map(item));
    menu("language-menu")
        .label("Language spoken")
        .w(w)
        .border(1.0, t.line)
        .child(row().gap(2.0).child(column(&single[..half])).child(column(&single[half..])))
        .child(item(mixed))
        .child(note("Igbo is missing because Deepgram cannot write it down yet.").px(sp::S2).py(sp::S1))
        .anchored("language".to_owned(), Side::Bottom, Align::Start, sp::S1)
        .modal(true, |s: &mut AppState| s.ui.settings.languages_open = false)
}

fn key(s: &AppState) -> El {
    let ui = &s.ui.settings;
    let t = &*NAVE;
    match ui.key_mode {
        KeyMode::Typing => return key_field(s, true),
        KeyMode::Removing => return removing(),
        KeyMode::Shown => {}
    }
    let small = |key: &str, label: &str, v: Variant| {
        button(Some(label), None, v, Size::Small).key(key.to_owned())
    };
    let (c, title, sub) = match ui.key {
        KeyState::Unknown => return note("Looking for a saved key…"),
        KeyState::Missing => {
            return col()
                .gap(sp::S3)
                .child(state_line(
                    t.warn,
                    "No key yet. Rhema cannot listen without one.",
                ))
                .child(key_field(s, false));
        }
        KeyState::Unreadable => {
            return col()
                .gap(sp::S3)
                .child(state_line(t.warn, "This computer’s password store could not be read, so a saved key cannot be used."))
                .child(key_field(s, false));
        }
        KeyState::Saved => (t.ok, "Key saved", "In this computer’s password store."),
        KeyState::ThisTimeOnly => (
            t.warn,
            "Key in use until you close Rhema",
            "This computer’s password store refused to keep it.",
        ),
        KeyState::FromEnvironment => (
            t.ok,
            "Key from the environment",
            "Set as DEEPGRAM_API_KEY on this computer. It is used instead of any key saved here, and can only be changed there.",
        ),
    };
    let mut check = small("key-check", "Check key", Variant::Neutral).on_press(settings::check_key);
    if ui.key_check == KeyCheck::Asking {
        check = disabled(check);
    }
    let mut acts = row().gap(sp::S2).child(check);
    if ui.key != KeyState::FromEnvironment {
        acts = acts
            .child(small("key-replace", "Replace…", Variant::Neutral).on_press(settings::type_key))
            .child(grow())
            .child(
                small("key-remove", "Remove", Variant::Quiet).mr(-10.0)
                    .on_press(|s: &mut AppState| s.ui.settings.key_mode = KeyMode::Removing),
            );
    }
    let mut out = col()
        .gap(sp::S3)
        .child(
            col()
                .gap(2.0)
                .child(
                    row()
                        .gap(sp::S2)
                        .items_center()
                        .child(super::super::widgets::dot(7.0, c))
                        .child(text(title).font(ty::BASE_MEDIUM).color(t.ink)),
                )
                .child(note(sub)),
        )
        .child(acts);
    if let Some(l) = match &ui.key_check {
        KeyCheck::None => None,
        KeyCheck::Asking => Some(state_line(t.mute, "Asking Deepgram…")),
        KeyCheck::Good => Some(state_line(t.ok, "Deepgram accepts this key.")),
        KeyCheck::Bad(why) => Some(state_line(t.warn, why.clone())),
    } {
        out = out.child(l.key("key-check-result"));
    }
    out
}

fn key_field(s: &AppState, cancel: bool) -> El {
    let t = &*NAVE;
    let edit = &s.ui.settings.key_edit;
    let field = row()
        .h(h::BUTTON)
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .radius(r::MD)
        .fill(t.well)
        .items_center()
        .child(
            secret_input(edit, ty::BASE)
                .key(KEY_FIELD)
                .label("Deepgram key")
                .placeholder("Paste your key", t.mute)
                .color(t.ink)
                .grow(1.0)
                .on_secret_edit(|s: &mut AppState| &mut s.ui.settings.key_edit)
                .on_submit(settings::save_key),
        );
    let mut save = button(Some("Save key"), None, Variant::Primary, Size::Regular)
        .key("key-save")
        .on_press(settings::save_key);
    if edit.is_empty() {
        save = disabled(save);
    }
    let mut line = row().gap(sp::S2).items_center().child(field);
    if cancel {
        line = line.child(
            button(Some("Cancel"), None, Variant::Quiet, Size::Regular)
                .key("key-cancel")
                .on_press(|s: &mut AppState| {
                    s.ui.settings.key_mode = KeyMode::Shown;
                    s.ui.settings.key_edit.clear_and_hide();
                }),
        );
    }
    line.child(save)
}

fn removing() -> El {
    let t = &*NAVE;
    col()
        .gap(sp::S3)
        .child(
            text("Remove the saved key? Rhema cannot listen until you add one again.")
                .font(ty::BASE)
                .color(t.ink)
                .wrap(),
        )
        .child(
            row()
                .gap(sp::S2)
                .child(
                    button(Some("Remove key"), None, Variant::Neutral, Size::Small)
                        .key("key-remove-yes")
                        .on_press(settings::remove_key),
                )
                .child(
                    button(Some("Keep it"), None, Variant::Quiet, Size::Small)
                        .key("key-remove-no")
                        .on_press(|s: &mut AppState| s.ui.settings.key_mode = KeyMode::Shown),
                ),
        )
}
