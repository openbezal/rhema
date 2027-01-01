//! The Bible live desk (02-bible-workspace §1): a 56 px top bar over four columns.

mod bible;
pub use bible::{LIST_KEY, verse_key};
mod data;
mod detections;
mod finder;
mod hearing;
mod outputs;
pub use outputs::screen_window;
mod screens;
mod setup;
mod songs;
pub use screens::{LIVE_LIST_KEY, ON_AIR_PART_KEY};
pub(crate) mod settings;
pub mod themes;
mod widgets;

use rhema_core::{Action, OperatorVia};
use rune::{Cx, El, Icon, Tx, col, el, icon, row, text};

use crate::icons;
use crate::keymap::{self, GROUPS};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, Product, Toast, dispatch, undo_clear};
use widgets::{Size, Variant, button, dot, grow};

/// Hover tracking for cards whose actions appear on hover.
fn set_hover(s: &mut AppState, key: &str, on: bool) {
    if on {
        s.ui.hovered = Some(key.to_owned());
    } else if s.ui.hovered.as_deref() == Some(key) {
        s.ui.hovered = None;
    }
}

/// Column widths for a window `w` points wide (UI-01, UI-101): CSS grid
/// `minmax(250,1fr) minmax(280,1.1fr) minmax(0,1.6fr) minmax(320,1.3fr)` with 8 px gaps and
/// margins; from 1920 up the extra width goes to the Bible. Below 1280, which only a small laptop
/// has, every column gives up some.
pub fn columns(w: f32) -> [f32; 4] {
    const LEAST: [f32; 4] = [250.0, 280.0, 0.0, 320.0];
    const SMALLEST: [f32; 4] = [230.0, 266.0, 0.0, 240.0];
    const FR: [f32; 4] = [1.0, 1.1, 1.6, 1.3];
    let small = ((1280.0 - w) / 256.0).clamp(0.0, 1.0);
    let min: [f32; 4] = std::array::from_fn(|i| LEAST[i] + (SMALLEST[i] - LEAST[i]) * small);
    const CAP: [f32; 4] = [420.0, 460.0, f32::INFINITY, 520.0];
    let avail = (w - 2.0 * sp::S2 - 3.0 * sp::S2).max(0.0);
    let mut frozen = [false; 4];
    let mut out = [0.0; 4];
    loop {
        let fixed: f32 = (0..4).filter(|&i| frozen[i]).map(|i| out[i]).sum();
        let share: f32 = (0..4).filter(|&i| !frozen[i]).map(|i| FR[i]).sum();
        let unit = ((avail - fixed) / share).max(0.0);
        let mut changed = false;
        for i in 0..4 {
            if !frozen[i] {
                out[i] = unit * FR[i];
                if out[i] < min[i] {
                    out[i] = min[i];
                    frozen[i] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    if w >= 1920.0 {
        let mut extra = 0.0;
        for i in [0, 1, 3] {
            if out[i] > CAP[i] {
                extra += out[i] - CAP[i];
                out[i] = CAP[i];
            }
        }
        out[2] += extra;
    }
    out
}

/// The desk view: `AppSpec::view`.
pub fn desk(s: &AppState, cx: &mut Cx<AppState>) -> El {
    // Clicks don't take keyboard focus, so Enter / Space keep driving the desk after a click.
    cx.keyboard_focus_only();
    let t = &*NAVE;
    // The desk is dark on a computer set to light too: Windows' own buttons must show on it.
    cx.caption_color(t.ink);
    let (w, hgt) = cx.window_size();
    let chrome = cx.chrome_insets();
    let banners = data::banners(s);
    let body_h = hgt - data::BANNER * banners.len() as f32;
    let body = match s.ui.product {
        _ if s.themes.is_open() => themes::screen(s, w, (body_h - sp::TOP_BAR - sp::S2).max(0.0)),
        _ if s.outputs.open => outputs::screen(s, w, body_h),
        Product::Bible => desk_columns(s, w, body_h),
        Product::Songs => songs::desk(s, w, body_h),
    };
    let body = if s.ui.settings.is_open() { settings::over(s, body, w, (body_h - sp::TOP_BAR).max(0.0)) } else { body };
    let mut root = col()
        .key("desk")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(atmos(w, hgt))
        .child(top_bar(s, w, chrome.leading, chrome.trailing))
        .children(banners)
        .child(body.grow(1.0).min_h(0.0));
    root = root
        .children(themes::overlays(s, hgt))
        .children(settings::overlay(s));
    if s.ui.help_open {
        root = root.child(help_sheet(hgt));
    }
    if let Some(d) = s.ui.data.dialog() {
        root = root.child(data::dialog(s, d, hgt));
    }
    if let Some(c) = &s.ui.confirm {
        root = root.child(confirm_dialog(&c.question));
    }
    if let Some(a) = &s.songs.ask {
        root = root.child(scrim(songs::dialog(a)));
    }
    if let Some(a) = &s.outputs.ask {
        root = root.child(outputs::ask_dialog(a));
    }
    if let Some(f) = &s.ui.finder {
        root = root.child(finder::over(f, w, hgt));
    }
    if s.setup.open {
        root = root.child(setup::screen(s));
    }
    if let Some(msg) = &s.ui.toast {
        root = root.child(toast(msg, w, hgt));
    }
    root
}

/// `atmos`: three soft radials behind everything (08 §1). Never under text that needs it.
fn atmos(w: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let layer = |cx: f32, cy: f32, rx: f32, ry: f32, c: rune::Color| {
        el().absolute(0.0, 0.0).size(w, hgt).radial_gradient(
            [cx, cy],
            [rx * 0.7, ry * 0.7],
            [(0.0, c), (1.0, c.alpha(0.0))],
        )
    };
    el().absolute(0.0, 0.0)
        .size(w, hgt)
        .inert()
        .child(layer(0.5, 1.12, 900.0, 340.0, t.atmos_green))
        .child(layer(0.9, 0.06, 760.0, 440.0, t.atmos_blue))
        .child(layer(0.1, 0.0, 640.0, 400.0, t.atmos_rose))
}

fn top_bar(s: &AppState, w: f32, lead: f32, trail: f32) -> El {
    let t = &*NAVE;
    // On a small laptop the buttons on the right are icons, and say what they are on hover.
    let words = w - lead - trail >= 1110.0;
    // Window controls are drawn over our bar: at the left on a Mac, at the right on Windows.
    // On a Mac, placeholders hold their place headless.
    let lights = if cfg!(target_os = "macos") && rune::is_headless() {
        Some(row().gap(sp::S2).mr(sp::S4).children((0..3).map(|_| dot(12.0, t.dot))))
    } else {
        (lead > 0.0).then(|| el().w((lead - sp::S5).max(68.0)))
    };
    let product = |label: &'static str, glyph: &'static Icon, p: Product| {
        let on = s.ui.product == p && !s.themes.is_open() && !s.ui.settings.is_open();
        button(Some(label), Some(glyph), if on { Variant::Neutral } else { Variant::Quiet }, Size::Regular)
            .key(format!("product-{}", label.to_lowercase()))
            .role("tab")
            .checked(on)
            .on_press(move |s: &mut AppState| {
                crate::outputs::close(s);
                themes::to_product(s, p);
            })
    };
    let products = row()
        .role("tablist")
        .gap(sp::S2)
        .child(product("Bible", &icons::BOOK, Product::Bible))
        .child(product("Songs", &icons::MUSIC, Product::Songs));

    let on_air = s.core.on_air;
    let (fill, ink) = if on_air { (t.live, t.live_ink) } else { (rune::Color::TRANSPARENT, t.soft) };
    let mut live_btn = row()
        .key("live")
        .role("button")
        .label(if on_air { "Live, on air" } else { "Live, off air" })
        .checked(on_air)
        .focusable(true)
        .h(h::BUTTON)
        .px(13.0)
        .gap(7.0)
        .radius(r::MD)
        .items_center()
        .fill(fill)
        .hover_group()
        .help(keymap::tip("Put the outputs on air", "L"))
        .on_press(|s: &mut AppState| {
            dispatch(s, Action::LiveToggle, OperatorVia::Ui);
        })
        .child(icon(&icons::ON_AIR, sp::ICON).color(ink).group_color(if on_air { ink } else { t.ink }))
        .child(text("LIVE").font(ty::STATE_BUTTON).color(ink).group_color(if on_air { ink } else { t.ink }));
    if !on_air {
        live_btn = live_btn.hover_fill(t.well);
    }
    let toggle = |key: &'static str, label: &'static str, glyph: &'static Icon, on: bool, tip: &'static str, action: Action| {
        button(Some(label), Some(glyph), if on { Variant::Neutral } else { Variant::Quiet }, Size::Regular)
            .key(key)
            .role("button")
            .checked(on)
            .help(tip)
            .on_press(move |s: &mut AppState| {
                dispatch(s, action.clone(), OperatorVia::Ui);
            })
    };
    let cleared = s.core.shows_cleared();
    let state = row()
        .key("state-group")
        .gap(sp::S2)
        .child(live_btn)
        .child(toggle(
            "black",
            "Black",
            &icons::HIDE,
            s.core.black,
            "Black out every output (B)",
            Action::Black,
        ))
        .child(toggle(
            "clear",
            "Clear",
            &icons::ERASER,
            cleared,
            match (cleared && s.core.can_restore(), s.core.shows.apart().then_some(s.core.desk)) {
                (true, _) => "Bring the words back",
                (false, None) => "Clear the text, keep the background (C)",
                (false, Some(rhema_core::Desk::Bible)) => "Clear the verse and leave the song (C)",
                (false, Some(rhema_core::Desk::Songs)) => "Clear the song and leave the verse (C)",
            },
            // Only this button restores: C and Esc always mean "take it off".
            if cleared && s.core.can_restore() { Action::Restore } else { Action::Clear },
        ));

    row()
        .key("top-bar")
        .h(sp::TOP_BAR)
        .items_center()
        .gap(sp::S2)
        .pl(sp::S5)
        .pr(trail + 14.0)
        // The system's own title bar is gone, so this is what the window is moved by.
        .window_drag()
        .children(lights)
        .child(text("Rhema").font(ty::BRAND).color(t.ink).mr(12.0))
        .child(products)
        .child(grow())
        .children(update_button(s))
        .child(state)
        .child(
            button(None, Some(&icons::SEARCH), Variant::Quiet, Size::Regular)
                .key("finder-open")
                .label("Search everything")
                .help(crate::finder::TIP)
                .on_press(crate::finder::open),
        )
        .child(
            button(words.then_some("New session"), Some(&icons::NEW), Variant::Quiet, Size::Regular)
                .key("new-session")
                .label("New session")
                .help(if words { "Finish this service and start a new one" } else { "New session" })
                .on_press(|s: &mut AppState| crate::data::open_new_session(s)),
        )
        .child(outputs_button(s, words))
        .child(
            button(
                words.then_some("Themes"),
                Some(&icons::PALETTE),
                if s.themes.is_open() && !s.ui.settings.is_open() {
                    Variant::Neutral
                } else {
                    Variant::Quiet
                },
                Size::Regular,
            )
            .key("themes")
            .label("Themes")
            .help("Themes (T)")
            .on_press(themes::toggle),
        )
        .child(
            button(
                None,
                Some(&icons::GEAR),
                if s.ui.settings.is_open() {
                    Variant::Neutral
                } else {
                    Variant::Quiet
                },
                Size::Regular,
            )
            .key("settings")
            .label("Settings")
            .help(concat!("Settings (", keymap::cmd!(","), ")"))
            .on_press(settings::toggle),
        )
}

/// Only there when a newer Rhema is ready and no service is going on.
fn update_button(s: &AppState) -> Option<El> {
    let v = crate::update::offered(s)?;
    let tip = match s.update.stage {
        crate::update::Stage::ByHand(_) => format!("Download Rhema {v}"),
        _ => format!("Restart with Rhema {v}. It takes a few seconds."),
    };
    let b = button(Some("Update"), Some(&icons::REFRESH), Variant::Primary, Size::Regular);
    Some(b.key("app-update").help(tip).on_press(crate::update::install))
}

fn outputs_button(s: &AppState, words: bool) -> El {
    let t = &*NAVE;
    let mut b = button(words.then_some("Outputs"), Some(&icons::CAST), Variant::Quiet, Size::Regular)
        .key("outputs")
        .label("Outputs")
        .checked(s.outputs.open)
        .help("Outputs (O)")
        .on_press(|s: &mut AppState| {
            if s.outputs.open { crate::outputs::close(s) } else { crate::outputs::open(s, None) }
        });
    if s.outputs.needs_attention() {
        b = if words { b } else { b.w(h::BUTTON + 14.0) };
        b = b.child(dot(7.0, t.warn)).label("Outputs, something needs attention");
    }
    if s.outputs.open { b.fill(t.raise) } else { b }
}

fn desk_columns(s: &AppState, w: f32, hgt: f32) -> El {
    let [c1, c2, c3, c4] = columns(w);
    let body_h = (hgt - sp::TOP_BAR - sp::S2).max(0.0);
    let column = |width: f32| col().w(width).h(body_h).gap(sp::S2).min_h(0.0);
    row()
        .key("columns")
        .gap(sp::S2)
        .px(sp::S2)
        .pb(sp::S2)
        .min_h(0.0)
        .child(
            column(c1)
                .child(hearing::transcript(s, c1, body_h))
                .child(hearing::queue(s, body_h)),
        )
        .child(
            column(c2)
                .child(detections::direct(s, c2))
                .child(detections::paraphrases(s, c2)),
        )
        .child(column(c3).child(bible::panel(s, c3)))
        .child(
            column(c4)
                .child(screens::main_output(s, c4))
                .child(screens::preview(s, c4))
                .child(screens::live_display(s)),
        )
}

fn confirm_dialog(question: &str) -> El {
    let t = &*NAVE;
    let card = col()
        .key("confirm")
        .role("dialog")
        .label(question.to_owned())
        .w(380.0)
        .padding(sp::S4 + 4.0)
        .gap(sp::S4)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(
            text(question.to_owned())
                .font(ty::ZONE_TITLE)
                .color(t.ink)
                .wrap(),
        )
        .child(
            row()
                .gap(sp::S2)
                .child(grow())
                .child(
                    button(Some("Cancel"), None, Variant::Neutral, Size::Regular)
                        .key("confirm-cancel")
                        .on_press(|s: &mut AppState| s.ui.confirm = None),
                )
                .child(
                    button(
                        Some("Go live anyway"),
                        None,
                        Variant::Primary,
                        Size::Regular,
                    )
                    .key("confirm-ok")
                    .on_press(|s: &mut AppState| {
                        crate::confirm(s);
                    }),
                ),
        )
        .on_escape(|s: &mut AppState, _: &mut Tx| s.ui.confirm = None);
    scrim(card)
}

/// A dialog card over a dimmed desk.
fn scrim(card: El) -> El {
    col().absolute(0.0, 0.0).w_full().h_full().fill(NAVE.scrim).items_center().justify_center().child(card)
}

fn help_sheet(hgt: f32) -> El {
    let t = &*NAVE;
    let rows = GROUPS.iter().flat_map(|(_, keys)| *keys).map(|(k, what)| {
        row()
            .gap(sp::S3)
            .child(text(*k).font(ty::META_STRONG).color(t.ink).w(72.0))
            .child(text(*what).font(ty::BASE).color(t.soft))
    });
    let card = col()
        .key("help")
        .role("dialog")
        .label("Keyboard shortcuts")
        .w(420.0)
        .padding(sp::S4 + 4.0)
        .gap(sp::S2)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(
            row()
                .child(text("Keyboard shortcuts").font(ty::ZONE_TITLE).color(t.ink))
                .child(grow())
                .child(
                    button(None, Some(&icons::X), Variant::Quiet, Size::Small)
                        .label("Close")
                        .on_press(|s: &mut AppState| s.ui.help_open = false),
                ),
        )
        // A small window scrolls the keys and keeps the title and × in sight.
        .child(col().key("help-list").gap(sp::S2).max_h(hgt - 120.0).min_h(0.0).scroll(rune::ScrollSpec::default()).children(rows))
        .on_escape(|s: &mut AppState, _: &mut Tx| s.ui.help_open = false);
    scrim(card)
}

fn toast(msg: &Toast, w: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let width = 420.0_f32.min(w - 32.0);
    let mut card = row()
        .h(h::BUTTON + 6.0)
        .px(sp::S4)
        .gap(sp::S2)
        .radius(r::MD)
        .items_center()
        .fill(t.raise)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 1.0,
            blur: 2.0,
            spread: 0.0,
            color: t.drop,
            inset: false,
        })
        .child(text(msg.text.clone()).font(ty::BASE_MEDIUM).color(t.ink));
    if msg.undo_song {
        card = card.pr(6.0).child(button(Some("Undo"), None, Variant::Quiet, Size::Small).key("toast-undo").on_press(crate::songs::undo_remove));
    } else if !msg.undo.is_empty() {
        card = card.pr(6.0).child(
            button(Some("Undo"), None, Variant::Quiet, Size::Small)
                .key("toast-undo")
                .on_press(undo_clear),
        );
    }
    let place = row()
        .key("toast")
        .role("status")
        .absolute((w - width) / 2.0, hgt - 64.0)
        .w(width)
        .justify_center()
        .child(card);
    if msg.undo.is_empty() && !msg.undo_song {
        place.inert()
    } else {
        place
    }
}

#[cfg(test)]
mod tests {
    use super::columns;

    #[test]
    fn columns_follow_the_grid() {
        let c = columns(1512.0);
        assert!((c.iter().sum::<f32>() - (1512.0 - 40.0)).abs() < 0.5);
        assert!(c[2] > c[3] && c[3] > c[1] && c[1] > c[0]);
        let small = columns(1280.0);
        assert!(small[0] >= 250.0 && small[1] >= 280.0 && small[3] >= 320.0);
        let smallest = columns(1008.0);
        assert!(smallest[2] > 230.0, "{smallest:?}");
        assert!((smallest.iter().sum::<f32>() - (1008.0 - 40.0)).abs() < 0.5);
        let wide = columns(2560.0);
        assert!(wide[0] <= 420.0 && wide[1] <= 460.0 && wide[3] <= 520.0);
        assert!((wide.iter().sum::<f32>() - (2560.0 - 40.0)).abs() < 0.5);
    }
}
