//! The Outputs screen (04-outputs §5, §7): every output with the picture it is sending on the
//! left, the selected one's settings on the right.

use rhema_core::{Desk, OutputId, OutputKind, OutputSpec, OutputState};
use rune::{Color, Cx, El, Pixels, ScrollSpec, SurfaceFit, col, el, row, text};

use super::widgets::{Size, Variant, button, dot, grow, switch, zone, zone_header};
use crate::outputs::{self, Ask};
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, icons};

mod editor;

/// What a full-screen output window draws: its picture on black, and nothing else.
pub fn screen_window(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let id = cx.window_key().and_then(|k| k.rsplit('-').next()).and_then(|n| n.parse().ok()).map(OutputId);
    let root = el().w_full().h_full().fill(Color::BLACK);
    match id.and_then(|id| s.outputs.screens.get(&id)) {
        Some(px) => root.child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fit)),
        None => root,
    }
}

pub fn status_colour(state: &OutputState) -> Color {
    let t = &*NAVE;
    match state {
        OutputState::Off => t.mute,
        OutputState::Opening => t.soft,
        OutputState::Live => t.ok,
        OutputState::WaitingForDisplay => t.warn,
        OutputState::Error(_) => t.danger,
    }
}

/// A 16:9 picture on black. `None` shows an empty well.
pub fn picture(px: Option<&Pixels>, w: f32, hgt: f32) -> El {
    let frame = el().size(w, hgt).radius(r::MD).clip_rounded(r::MD);
    match px {
        Some(px) => frame.fill(Color::BLACK).child(el().absolute(0.0, 0.0).size(w, hgt).pixels_fit(px, SurfaceFit::Fit)),
        None => frame.fill(NAVE.well),
    }
}

/// "Screen · 1920 × 1080", "NDI · 1920 × 1080 · 30 fps · see-through".
fn details(s: &AppState, o: &OutputSpec) -> String {
    match o.kind {
        OutputKind::Display => match s.outputs.display_of(o).map(|d| d.key.size).or(o.display.as_ref().map(|d| d.size)).filter(|z| z.0 > 0) {
            Some((w, h)) => format!("Screen · {w} × {h}"),
            None => "Screen".into(),
        },
        OutputKind::Ndi | OutputKind::Omt => {
            let sort = if o.kind == OutputKind::Omt { "OMT" } else { "NDI" };
            let key = if o.see_through { " · see-through" } else { "" };
            format!("{sort} · {} × {} · {} fps{key}", o.size.0, o.size.1, o.fps)
        }
    }
}

/// "Classic Dark", "Bible: Classic Dark · Songs: Lower Thirds", "Songs only: Lower Thirds".
fn looks(s: &AppState, o: &OutputSpec) -> String {
    let theme = |what| s.outputs.theme_name(o.theme_for(what));
    let page = s.outputs.settings.page_of(o.id);
    match page.map_or((o.bible, o.songs), |p| (p == Desk::Bible, p == Desk::Songs)) {
        (true, false) => format!("Bible only: {}", theme(Desk::Bible)),
        (false, true) => format!("Songs only: {}", theme(Desk::Songs)),
        _ if o.theme_for(Desk::Bible) == o.theme_for(Desk::Songs) => theme(Desk::Bible).to_string(),
        _ => format!("Bible: {} · Songs: {}", theme(Desk::Bible), theme(Desk::Songs)),
    }
}

/// Width of the settings column.
const EDITOR_W: f32 = 440.0;
/// Smallest useful output card.
const CARD_MIN: f32 = 320.0;

pub fn screen(s: &AppState, w: f32, hgt: f32) -> El {
    let list_w = w - 3.0 * sp::S2 - EDITOR_W;
    let body_h = (hgt - sp::TOP_BAR - sp::S2).max(0.0);
    row()
        .key("outputs-screen")
        .gap(sp::S2)
        .px(sp::S2)
        .pb(sp::S2)
        .min_h(0.0)
        .child(list(s, list_w).h(body_h))
        .child(editor::panel(s, EDITOR_W).h(body_h))
}

fn list(s: &AppState, w: f32) -> El {
    let t = &*NAVE;
    let o = &s.outputs;
    let on = o.settings.outputs.iter().filter(|o| o.enabled).count();
    let header = zone_header("Outputs", None)
        .child(text(format!("{on} of {} on", o.settings.outputs.len())).font(ty::META).color(t.mute))
        .child(grow())
        .child(add_button("add-screen", "Add screen", OutputKind::Display))
        .child(add_button("add-ndi", "Add NDI feed", OutputKind::Ndi))
        .child(add_button("add-omt", "Add OMT feed", OutputKind::Omt))
        .child(
            button(Some("Done"), None, Variant::Neutral, Size::Small).key("outputs-close").ml(sp::S2).mr(10.0).help("Back to the desk (Esc)").on_press(outputs::close),
        );
    let inner = w - 2.0 * sp::S4;
    let per_row = (((inner + sp::S4) / (CARD_MIN + sp::S4)).floor() as usize).clamp(1, if o.settings.outputs.len() <= 4 { 2 } else { 3 });
    let card_w = ((inner - sp::S4 * (per_row - 1) as f32) / per_row as f32).floor();
    let mut rows = col().px(sp::S4).pb(sp::S4).gap(sp::S4);
    for line in o.settings.outputs.chunks(per_row) {
        rows = rows.child(row().gap(sp::S4).children(line.iter().map(|spec| card(s, spec, card_w))));
    }
    let mut z = zone("outputs-list").w(w).child(header);
    if let Some(p) = &o.problem {
        z = z.child(
            row()
                .key("outputs-problem")
                .role("alert")
                .mx(sp::S4)
                .mb(sp::S3)
                .px(sp::S3)
                .py(sp::S2)
                .gap(sp::S2)
                .radius(r::MD)
                .fill(t.raise)
                .items_center()
                .child(dot(7.0, t.danger))
                .child(text(p.clone()).font(ty::BASE).color(t.ink).wrap().shrink())
                .child(grow())
                .child(button(Some("Try again"), None, Variant::Quiet, Size::Small).key("redraw").on_press(|s: &mut AppState| outputs::retry(s, None))),
        );
    }
    z.child(col().key("outputs-scroll").grow(1.0).min_h(0.0).pt(2.0).scroll(ScrollSpec::default()).child(rows))
}

/// The icon of each type of output, on its card and on the button that adds one.
fn glyph(kind: OutputKind) -> &'static rune::Icon {
    match kind {
        OutputKind::Display => &icons::SCREEN,
        OutputKind::Ndi => &icons::CAST,
        OutputKind::Omt => &icons::BROADCAST,
    }
}

fn add_button(key: &str, label: &str, kind: OutputKind) -> El {
    button(Some(label), Some(glyph(kind)), Variant::Quiet, Size::Small).key(key.to_owned()).on_press(move |s: &mut AppState| outputs::add(s, kind))
}

/// One output: its picture, name, what it is doing, and its switch.
fn card(s: &AppState, o: &OutputSpec, w: f32) -> El {
    let t = &*NAVE;
    let id = o.id;
    let report = s.outputs.report(id);
    let selected = s.outputs.selected == Some(id);
    let pad = sp::S2;
    let pic_w = w - 2.0 * pad;
    let pic_h = (pic_w * 9.0 / 16.0).round();
    let starting = report.state == OutputState::Opening;
    let px = s.outputs.pictures.get(&id).filter(|_| o.enabled && !starting);
    let mut pic = picture(px, pic_w, pic_h);
    if starting {
        pic = pic.items_center().justify_center().child(text("Starting…").key(format!("output-starting-{}", id.0)).font(ty::BASE_MEDIUM).color(t.mute));
    }
    let colour = status_colour(&report.state);
    let words = if matches!(report.state, OutputState::Error(_) | OutputState::WaitingForDisplay) { colour } else { t.soft };
    let mut title = row().gap(sp::S2).items_center().child(text(o.name.clone()).font(ty::BASE_STRONG).color(t.ink).shrink().truncate());
    if o.main {
        title = title.child(tag("Main"));
    }
    if s.outputs.is_edited(id) {
        title = title.child(text("Not saved").font(ty::META).color(t.warn));
    }
    let mut about = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(title)
        .child(text(details(s, o)).font(ty::META).color(t.mute).truncate())
        .child(text(looks(s, o)).font(ty::META).color(t.mute).truncate().key(format!("output-looks-{}", id.0)));
    // The switch already says Off.
    if o.enabled || report.state != OutputState::Off {
        about = about.child(row().gap(6.0).items_center().child(dot(7.0, colour)).child(text(s.outputs.status_line(id)).font(ty::META).color(words).shrink().truncate().key(format!("output-status-{}", id.0))));
    }
    if report.cut_off {
        about = about.child(text("Some words do not fit on this output").font(ty::META).color(t.warn).truncate());
    }
    let kind = row()
        .key(format!("output-kind-{}", id.0))
        .w(36.0)
        .min_w(36.0)
        .h(36.0)
        .radius(r::MD)
        .fill(t.raise)
        .items_center()
        .justify_center()
        .child(rune::icon(glyph(o.kind), 20.0).color(if o.enabled { t.accent } else { t.mute }));
    let mut foot = row().h(88.0).px(sp::S1).gap(sp::S3).items_center().child(kind).child(about);
    if matches!(report.state, OutputState::Error(_)) {
        foot = foot.child(button(Some("Try again"), None, Variant::Quiet, Size::Small).key(format!("output-retry-{}", id.0)).on_press(move |s: &mut AppState| outputs::retry(s, Some(id))));
    }
    foot = foot.child(switch(&format!("output-on-{}", id.0), if o.enabled { "On" } else { "Off" }, o.enabled).on_press(move |s: &mut AppState| {
        let on = s.outputs.settings.get(id).is_some_and(|o| o.enabled);
        outputs::set_enabled(s, id, !on);
    }));
    col()
        .key(format!("output-{}", id.0))
        .role("button")
        .label(format!("Edit {}", o.name))
        .checked(selected)
        .w(w)
        .padding(pad)
        .radius(r::ZONE)
        .fill(if selected { t.sel } else { t.zone2 })
        .hover_fill(if selected { t.sel } else { t.well })
        .child(pic)
        .child(foot)
        .on_press(move |s: &mut AppState| outputs::select(s, id))
}

pub fn tag(label: &str) -> El {
    let t = &*NAVE;
    row().h(18.0).px(6.0).radius(r::XS).fill(t.sel).items_center().child(text(label.to_owned()).font(ty::BADGE).color(t.accent))
}

pub fn ask_dialog(a: &Ask) -> El {
    let t = &*NAVE;
    super::scrim(
        col()
            .key("output-ask")
            .role("dialog")
            .label(a.title.clone())
            .w(400.0)
            .padding(sp::S5)
            .gap(sp::S2)
            .radius(r::ZONE)
            .fill(t.raise)
            .child(text(a.title.clone()).font(ty::ZONE_TITLE).color(t.ink).wrap())
            .child(text(a.detail.clone()).font(ty::BASE).color(t.soft).wrap())
            .child(
                row()
                    .mt(sp::S2)
                    .gap(sp::S2)
                    .child(grow())
                    .child(button(Some(a.go), None, Variant::Quiet, Size::Regular).key("ask-go").on_press(|s: &mut AppState| outputs::answer(s, true)))
                    .child(button(Some(a.keep), None, Variant::Primary, Size::Regular).key("ask-keep").on_press(|s: &mut AppState| outputs::answer(s, false))),
            )
            .on_escape(|s: &mut AppState, _: &mut rune::Tx| outputs::answer(s, false)),
    )
}
