//! The selected output's settings. Nothing changes on the output until Save.

use rhema_core::outputs::{OUTPUT_RATES, OUTPUT_SIZES};
use rhema_core::{Desk, OutputKind, OutputSpec};
use rune::{El, ScrollSpec, col, el, row, text, text_input};

use super::super::widgets::{Size, Variant, button, choice, close_button, disabled, grow, segments, switch, zone, zone_header};
use crate::outputs::{self, edit};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::AppState;

const NAME_KEY: &str = "output-name";
const KINDS: [OutputKind; 3] = [OutputKind::Display, OutputKind::Ndi, OutputKind::Omt];

/// A labelled setting.
fn field(label: &str, control: El) -> El {
    col().gap(6.0).child(text(label.to_owned()).font(ty::META).color(NAVE.mute)).child(control)
}

fn note(words: &str) -> El {
    text(words.to_owned()).font(ty::META).color(NAVE.mute).wrap()
}

/// A well holding a list of choices.
fn choices(key: &str, items: Vec<El>) -> El {
    col().key(key.to_owned()).role("radiogroup").padding(sp::S1).gap(2.0).radius(r::MD).fill(NAVE.well).children(items)
}

pub fn panel(s: &AppState, w: f32) -> El {
    let t = &*NAVE;
    let z = zone("output-editor").w(w);
    let close = close_button("outputs-close").on_press(outputs::close);
    let Some(e) = s.outputs.editing() else { return z.child(zone_header("Choose an output", None).pr(sp::S4).child(grow()).child(close)) };
    let id = e.id;
    let main = s.outputs.settings.main().is_some_and(|m| m.id == id);
    let header = zone_header("Settings", None).pr(sp::S4).child(
        button(Some("Duplicate"), None, Variant::Quiet, Size::Small).key("output-duplicate").help("Copy this output, turned off").on_press(move |s: &mut AppState| outputs::duplicate(s, id)),
    );
    let remove = button(Some("Remove"), None, Variant::Quiet, Size::Small).key("output-remove").on_press(move |s: &mut AppState| outputs::remove(s, id));
    let header = header.child(if main { disabled(remove).help("The main output cannot be removed") } else { remove }).child(grow()).child(close);

    let name = row().h(h::BUTTON).px(sp::S3).radius(r::MD).fill(t.well).items_center().child(
        text_input(&s.outputs.name, ty::BASE_MEDIUM)
            .key(NAME_KEY)
            .label("Name")
            .single_line()
            .placeholder("Name", t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| &mut s.outputs.name)
            .on_submit(|s: &mut AppState, tx: &mut rune::Tx| {
                outputs::save(s);
                tx.blur();
            }),
    );
    // One made on another computer and brought over still says what it is.
    let kinds: &[&str] = if super::HAS_OMT || e.kind == OutputKind::Omt { &["Full screen", "NDI", "OMT"] } else { &["Full screen", "NDI"] };
    let at = KINDS.iter().position(|k| *k == e.kind);
    let kind = segments("output-kind", "Send to", kinds, at, |s, i| edit(s, |e| e.kind = KINDS.get(i).copied().unwrap_or(e.kind)));
    let kind = if e.kind == OutputKind::Omt { col().gap(6.0).child(kind).child(note("Works with vMix 29, and with OBS once its OMT plugin is installed.")) } else { kind };

    let mut form = col().px(sp::S4).pb(sp::S4).gap(sp::S4).child(field("Name", name)).child(field("Send to", kind));
    form = match e.kind {
        OutputKind::Display => form.child(field("Display", displays(s, e))),
        OutputKind::Ndi | OutputKind::Omt => feed(form, e),
    };
    form = form.child(field("Bible and songs", shows(s, e)));
    let main_switch = row()
        .gap(sp::S2)
        .items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text("Main output").font(ty::BASE_MEDIUM).color(t.ink)).child(note("A theme picked in Themes is used here.")))
        .child(switch("output-main", if e.main { "On" } else { "Off" }, e.main).on_press(|s: &mut AppState| edit(s, |e| e.main = !e.main)));
    form = form.child(if main { main_switch.help("To change it, turn this on for another output") } else { main_switch });

    let problem = s.outputs.settings.problem(e);
    let changed = s.outputs.is_edited(id);
    let mut save = button(Some("Save"), None, Variant::Primary, Size::Regular).key("output-save").on_press(outputs::save);
    let mut cancel = button(Some("Cancel"), None, Variant::Neutral, Size::Regular).key("output-cancel").on_press(outputs::cancel_edit);
    if !changed || problem.is_some() {
        save = disabled(save);
    }
    if !changed {
        cancel = disabled(cancel);
    }
    let foot = row()
        .h(56.0)
        .px(sp::S4)
        .gap(sp::S2)
        .items_center()
        .child(text(problem.unwrap_or_default()).font(ty::META).color(t.warn).shrink().wrap().key("output-problem"))
        .child(grow())
        .child(cancel)
        .child(save);
    z.child(header).child(col().key("editor-scroll").grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(form)).child(el().h(1.0).fill(t.line)).child(foot)
}

fn displays(s: &AppState, e: &OutputSpec) -> El {
    let mut items: Vec<El> = s
        .outputs
        .displays
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let size = format!("{} × {}", d.key.size.0, d.key.size.1);
            let about = if d.has_desk { format!("This window is here · {size}") } else { size };
            choice(format!("display-{i}"), "radio", &d.label, Some(about), s.outputs.display_of(e).is_some_and(|x| x.key == d.key)).on_press(move |s: &mut AppState| outputs::choose_display(s, i))
        })
        .collect();
    if let Some(k) = &e.display
        && s.outputs.display_of(e).is_none()
    {
        let name = k.name.as_deref().unwrap_or("Saved display");
        items.push(choice("display-missing".into(), "radio", name, Some("Not connected".into()), true));
    }
    let list = choices("output-displays", items);
    if s.outputs.displays.len() <= 1 { col().gap(6.0).child(list).child(note("Connect a projector or TV and it appears here.")) } else { list }
}

fn feed(form: El, e: &OutputSpec) -> El {
    let size = OUTPUT_SIZES.iter().position(|z| *z == e.size);
    let rate = OUTPUT_RATES.iter().position(|r| *r == e.fps);
    let mut form = form
        .child(field("Picture size", segments("output-size", "Picture size", &["720p", "1080p", "4K"], size, |s, i| edit(s, |e| e.size = OUTPUT_SIZES.get(i).copied().unwrap_or(e.size)))))
        .child(field("Frames per second", segments("output-fps", "Frames per second", &["24", "25", "30", "60"], rate, |s, i| edit(s, |e| e.fps = OUTPUT_RATES.get(i).copied().unwrap_or(e.fps)))))
        .child(field("Background", segments("output-alpha", "Background", &["Solid", "See-through"], Some(e.see_through as usize), |s, i| edit(s, |e| e.see_through = i == 1))));
    if e.see_through {
        form = form.child(field("When Black is on", segments("output-black", "When Black is on", &["Show nothing", "Solid black"], Some(e.solid_black as usize), |s, i| edit(s, |e| e.solid_black = i == 1))));
    }
    form
}

/// The Bible and songs each have a switch and a theme of their own on every output.
fn shows(s: &AppState, e: &OutputSpec) -> El {
    let t = &*NAVE;
    let what = s.outputs.editing_for;
    let tabs = segments("output-for", "Settings for", &["Bible", "Songs"], Some((what == Desk::Songs) as usize), |s, i| s.outputs.editing_for = if i == 1 { Desk::Songs } else { Desk::Bible });
    let (label, off) = match what {
        Desk::Bible => ("Show Bible verses here", "Verses do not change this output."),
        Desk::Songs => ("Show songs here", "Songs do not change this output."),
    };
    if let Some(page) = s.outputs.settings.page_of(e.id).filter(|p| *p != what) {
        let to = s.outputs.settings.monitored(what).map(|o| o.name.clone()).unwrap_or_default();
        let why = match page {
            Desk::Bible => format!("Songs go to {to}, picked on the Songs page. This output shows only the Bible."),
            Desk::Songs => format!("Verses go to {to}, picked on the Bible page. This output shows only songs."),
        };
        return col().gap(sp::S2).child(tabs).child(note(&why));
    }
    let on = e.shows(what);
    let turn = row().h(h::BUTTON).gap(sp::S2).items_center().child(text(label).font(ty::BASE_MEDIUM).color(t.ink)).child(grow()).child(
        switch("output-shows", if on { "On" } else { "Off" }, on).on_press(move |s: &mut AppState| {
            edit(s, |e| match what {
                Desk::Bible => e.bible = !on,
                Desk::Songs => e.songs = !on,
            });
        }),
    );
    let body = col().gap(sp::S2).child(tabs).child(turn);
    if on { body.child(field(if what == Desk::Songs { "Theme for songs" } else { "Theme for the Bible" }, themes(s, e, what))) } else { body.child(note(off)) }
}

fn themes(s: &AppState, e: &OutputSpec, what: Desk) -> El {
    let chosen = e.theme_for(what);
    let mut items: Vec<El> = s
        .outputs
        .themes
        .iter()
        .map(|th| {
            let id = th.id.clone();
            choice(format!("theme-{}", th.id), "radio", &th.name, None, *th.id == *chosen).on_press(move |s: &mut AppState| edit(s, |e| e.set_theme(what, id.to_string())))
        })
        .collect();
    if !s.outputs.themes.iter().any(|t| *t.id == *chosen) {
        items.push(choice("theme-missing".into(), "radio", "Missing theme", Some("A plain one is used".into()), true));
    }
    choices("output-themes", items)
}
