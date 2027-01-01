//! Settings: a panel over whatever was on screen, as large as its fullest section and no larger.
//! Sections on the left, the chosen one beside them. There is no Save button anywhere: a change applies and is kept at once.

mod about;
mod books;
mod files;
mod hymnals;
mod listening;
mod parts;
mod remote;
mod shortcuts;
mod verses;

use rune::{El, Icon, col, el, icon, row, text};

use super::themes::{self, Then};
use super::widgets::{Size, Variant, button, grow, zone, zone_header};
use crate::settings::{self, Section};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

const NAV_W: f32 = 208.0;
/// The panel keeps one size for every section, so nothing moves when changing between them.
const PANEL: (f32, f32) = (1120.0, 696.0);

/// The gear, and ⌘,.
pub(crate) fn toggle(s: &mut AppState) {
    if s.ui.settings.is_open() {
        settings::close(s);
    } else if s.themes.is_open() {
        themes::leave(s, Then::Settings);
    } else {
        settings::open(s, s.ui.settings.last);
    }
}

/// The panel over `under`, which stays in sight but takes no clicks. The top bar stays free, so
/// LIVE, Black and Clear are always at hand.
pub(super) fn over(s: &AppState, under: El, w: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let (pw, ph) = (PANEL.0.min(w - 2.0 * sp::S2), PANEL.1.min(hgt - sp::S2));
    let panel = col()
        .key("settings-panel")
        .role("dialog")
        .label("Settings")
        .absolute(((w - pw) / 2.0).floor(), ((hgt - sp::S2 - ph) / 2.0).max(0.0).floor())
        .size(pw, ph)
        .pt(sp::S2)
        .radius(r::ZONE + sp::S2)
        .fill(t.bg)
        // A click between the settings must not reach the dimmed desk, which closes the panel.
        .on_press(|_: &mut AppState| {})
        .child(screen(s, pw, ph - 2.0 * sp::S2));
    let shade = el()
        .key("settings-shade")
        .absolute(0.0, 0.0)
        .size(w, hgt)
        .fill(t.scrim)
        .on_press(settings::close);
    col().w(w).h(hgt).child(col().w(w).h(hgt).inert().child(under)).child(shade).child(panel)
}

fn screen(s: &AppState, w: f32, body_h: f32) -> El {
    let section = s.ui.settings.open.unwrap_or_default();
    let room = w - 2.0 * sp::S2 - NAV_W - sp::S2;
    let page = match section {
        Section::Listening => listening::view(s, room, body_h),
        Section::Verses => verses::view(s, room, body_h),
        Section::Books => books::view(s, room, body_h),
        Section::Hymnals => hymnals::view(s, room, body_h),
        Section::Remote => remote::view(s, room, body_h),
        Section::Data => files::view(s, room, body_h),
        Section::Shortcuts => shortcuts::view(room, body_h),
        Section::About => about::view(s, room, body_h),
    };
    row()
        .key("settings-screen")
        .gap(sp::S2)
        .px(sp::S2)
        .pb(sp::S2)
        .min_h(0.0)
        .child(nav(section, body_h))
        .child(page.key(format!("settings-{}", section.key())))
}

fn glyph(s: Section) -> &'static Icon {
    match s {
        Section::Listening => &icons::MIC,
        Section::Verses => &icons::BOOK,
        Section::Books => &icons::PENCIL,
        Section::Hymnals => &icons::MUSIC,
        Section::Remote => &icons::NETWORK,
        Section::Data => &icons::DRIVE,
        Section::Shortcuts => &icons::KEYBOARD,
        Section::About => &icons::INFO,
    }
}

fn nav(open: Section, hgt: f32) -> El {
    let t = &*NAVE;
    let items = Section::ALL.into_iter().map(|sec| {
        let on = sec == open;
        let fg = if on { t.ink } else { t.soft };
        let it = row()
            .key(format!("section-{}", sec.key()))
            .role("tab")
            .checked(on)
            .label(sec.label())
            .focusable(true)
            .h(h::BUTTON)
            .px(sp::S2)
            .gap(10.0)
            .radius(r::SM)
            .items_center()
            .hover_group()
            .child(icon(glyph(sec), sp::ICON).color(if on { t.accent } else { t.mute }))
            .child(
                text(sec.label())
                    .font(ty::BASE_MEDIUM)
                    .color(fg)
                    .group_color(t.ink),
            )
            .on_press(move |s: &mut AppState| settings::open(s, sec));
        if on {
            it.fill(t.sel)
        } else {
            it.hover_fill(t.well)
        }
    });
    zone("settings-nav")
        .w(NAV_W)
        .h(hgt)
        .child(zone_header("Settings", None))
        .child(col().role("tablist").px(sp::S2).gap(2.0).children(items))
        .child(grow())
        .child(
            text("Changes save by themselves.")
                .font(ty::META)
                .color(t.mute)
                .wrap()
                .px(sp::S4)
                .pb(sp::S4),
        )
}

/// The question in front of everything: letting other devices in.
pub(super) fn overlay(s: &AppState) -> Option<El> {
    (s.ui.settings.is_open() && s.ui.settings.ask_network).then(ask_network)
}

fn ask_network() -> El {
    let t = &*NAVE;
    let para = |s: &str| text(s.to_owned()).font(ty::BASE).color(t.soft).wrap();
    let card = col()
        .key("ask-network")
        .role("dialog")
        .label("Let other devices control the screen?")
        .modal_trap()
        .w(460.0)
        .padding(sp::S5)
        .gap(sp::S4)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(text("Let other devices control the screen?").font(ty::ZONE_TITLE).color(t.ink).role("heading"))
        .child(para("Phones, tablets and computers on this network will be able to change what is on screen and see which verse is showing."))
        .child(para("Over HTTP they must send the access code Rhema gives you. OSC has no code, so over OSC only the devices you list can get in."))
        .child(para("Do this only on a network you trust, never on the visitors’ Wi-Fi."))
        .child(
            row()
                .gap(sp::S2)
                .child(grow())
                .child(
                    button(Some("Cancel"), None, Variant::Quiet, Size::Regular)
                        .key("network-cancel")
                        .on_press(|s: &mut AppState| s.ui.settings.ask_network = false),
                )
                .child(
                    button(Some("Allow other devices"), None, Variant::Primary, Size::Regular)
                        .key("network-allow")
                        .on_press(settings::allow_network),
                ),
        );
    col()
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(t.scrim)
        .items_center()
        .justify_center()
        .child(card)
}
