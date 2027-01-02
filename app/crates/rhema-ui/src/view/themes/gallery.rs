//! The gallery: every theme as a real picture, with the chosen one large beside them.

use std::sync::Arc;

use rhema_core::Desk;
use rhema_program::theme::Background;
use rhema_program::Theme;
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text, text_input};

use super::super::widgets::{Size, Variant, button, close_button, disabled, dot, grow, zone, zone_header};
use super::panel::summary;
use super::picture::thumb;
use super::place::Part;
use super::sample::{FRAME, Sample};
use super::state::{Menu, Rename};
use super::{ask_delete, ask_export, ask_import, commit_rename, duplicate, edit, listed, main_theme_for, selected, use_for_songs, use_on_main, used_by};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

const RATIO: f32 = FRAME.1 / FRAME.0;
const CARD_TEXT: f32 = 44.0;
const FACT: f32 = 30.0;

fn side_w(w: f32) -> f32 {
    (w * 0.3).clamp(384.0, 560.0).round()
}

pub(super) fn view(s: &AppState, w: f32, body_h: f32) -> El {
    let side = side_w(w);
    let left = w - 3.0 * sp::S2 - side;
    let all = s.services.themes.all();
    let (built_in, own): (Vec<_>, Vec<_>) = all.into_iter().partition(|t| t.builtin);
    let inner = left - 2.0 * sp::S4;
    let cols = if inner >= 1500.0 { 4.0 } else { 3.0 };
    let card_w = ((inner - (cols - 1.0) * sp::S4) / cols).floor();

    let header = zone_header("Themes", None)
        .pr(sp::S4)
        .child(grow())
        .child(button(Some("Import"), Some(&icons::IMPORT), Variant::Quiet, Size::Small).key("theme-import").help("Bring in a theme file").on_press(|_: &mut AppState, tx: &mut Tx| ask_import(tx)))
        .child(
            button(Some("New theme"), Some(&icons::PLUS), Variant::Primary, Size::Small)
                .key("theme-new")
                .on_press(|s: &mut AppState| s.themes.menu = if s.themes.menu == Some(Menu::New) { None } else { Some(Menu::New) }),
        );
    let chosen = selected(s);
    let header = if chosen.is_none() { header.child(close_button("themes-close").on_press(super::close)) } else { header };
    let grid = |themes: &[Arc<Theme>]| {
        row().flex_wrap().gap(sp::S4).children(themes.iter().map(|t| card(s, t, card_w, chosen.as_ref().is_some_and(|c| c.id == t.id))))
    };
    let own_part = if own.is_empty() {
        col()
            .h(120.0)
            .radius(r::LG)
            .fill(NAVE.well)
            .items_center()
            .justify_center()
            .gap(sp::S1)
            .child(text("No themes of your own yet").font(ty::BASE_STRONG).color(NAVE.ink))
            .child(text("Start a new one, or edit a built-in theme to make a copy.").font(ty::META).color(NAVE.mute))
    } else {
        grid(&own)
    };
    let list = zone("theme-gallery").w(left).h(body_h).child(header).child(
        col()
            .key("theme-grid")
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S4)
            .pb(sp::S4)
            .clip_fade(0.0, 0.0, 0.0, 16.0)
            .scroll(ScrollSpec::default())
            .child(section("Your themes"))
            .child(own_part)
            .child(section("Built in").pt(sp::S4))
            .child(grid(&built_in)),
    );
    let mut root = row().key("theme-gallery-page").px(sp::S2).pb(sp::S2).gap(sp::S2).child(list);
    if let Some(t) = chosen {
        root = root.child(details(s, &t, side, body_h));
    }
    root
}

fn section(name: &str) -> El {
    text(name.to_owned()).font(ty::META_STRONG).color(NAVE.mute).role("heading").pt(2.0).pb(sp::S2)
}

fn card(s: &AppState, theme: &Arc<Theme>, w: f32, on: bool) -> El {
    let t = &*NAVE;
    let id = theme.id.clone();
    let mut pic = el().w(w).h(w * RATIO).radius(r::MD).child(thumb(s, format!("thumb-{id}"), theme, 0, Sample::Short, w, r::MD));
    pic = if on { pic.outline(2.0, 0.0, t.accent) } else { pic.outline(1.0, 0.0, t.line) };
    let users = used_by(s, &id);
    let mut line = row().gap(6.0).items_center();
    line = if users.is_empty() {
        line.child(text(summary(theme, Part::Layout)).font(ty::META).color(t.mute).truncate())
    } else {
        // Green: in use. Red is only ever for what is on air.
        line.child(dot(6.0, t.ok)).child(text(listed(&users)).font(ty::META).color(t.soft).truncate())
    };
    let (pick, open) = (id.clone(), id.clone());
    col()
        .key(format!("theme-{id}"))
        .role("radio")
        .checked(on)
        .label(theme.name.clone())
        .focusable(true)
        .w(w)
        .radius(r::MD)
        .hover_group()
        .child(pic)
        .child(
            col()
                .h(CARD_TEXT)
                .justify_center()
                .gap(1.0)
                .child(text(theme.name.clone()).font(ty::BASE_MEDIUM).color(if on { t.ink } else { t.soft }).group_color(t.ink).truncate())
                .child(line),
        )
        .on_press(move |s: &mut AppState| {
            commit_rename(s);
            s.themes.selected = Some(pick.clone());
            s.themes.menu = None;
        })
        .on_double_press(move |s: &mut AppState| edit(s, &open))
}

/// The chosen theme: large, with other kinds of text, its facts and what can be done with it.
fn details(s: &AppState, theme: &Arc<Theme>, w: f32, hgt: f32) -> El {
    let t = &*NAVE;
    let inner = w - 2.0 * sp::S4;
    let id = theme.id.clone();
    let users = used_by(s, &id);

    let close = close_button("themes-close").on_press(super::close);
    let name = match s.themes.rename.as_ref().filter(|r| r.id == id) {
        Some(rn) => row()
            .h(sp::ZONE_HEADER)
            .pl(sp::S4 - sp::S2)
            .pr(sp::S4)
            .items_center()
            .child(
                row().grow(1.0).h(h::BUTTON_SMALL + 2.0).px(sp::S2).radius(r::SM).items_center().fill(t.raise).border(1.0, t.accent).child(
                    text_input(&rn.edit, ty::ZONE_TITLE)
                        .key("theme-rename")
                        .label("Theme name")
                        .single_line()
                        .color(t.ink)
                        .grow(1.0)
                        .on_edit_opt(|s: &mut AppState| s.themes.rename.as_mut().map(|r| &mut r.edit))
                        .on_submit(|s: &mut AppState, _: &mut Tx| commit_rename(s))
                        .on_focus_lost(|s: &mut AppState, _: &mut Tx| commit_rename(s)),
                ),
            )
            .child(close),
        None => zone_header(&theme.name, None).pr(sp::S4).child(grow()).child(
            text(if theme.builtin { "Built in" } else { "Your theme" }).font(ty::META).color(t.mute),
        ).child(close),
    };

    let tile = ((inner - sp::S2) / 2.0).floor();
    let tile_h = tile * RATIO + 22.0;
    let fixed = sp::ZONE_HEADER + inner * RATIO + sp::S3 + h::BUTTON + sp::S4 * 2.0 + 5.0 * FACT + sp::S3 + h::BUTTON_SMALL + sp::S3;
    let two_rows = hgt - fixed >= 2.0 * tile_h + sp::S2;
    let small = |x: Sample| {
        col()
            .w(tile)
            .child(thumb(s, format!("detail-{}", x.key()), theme, 0, x, tile, r::SM))
            .child(row().h(22.0).items_center().child(text(x.caption(theme)).font(ty::META).color(t.mute)))
    };
    let mut tiles = col().gap(sp::S2).child(row().gap(sp::S2).child(small(Sample::Long)).child(small(Sample::Two)));
    if two_rows {
        tiles = tiles.child(row().gap(sp::S2).child(small(Sample::Yoruba)).child(small(Sample::Empty)));
    }

    let e = id.clone();
    // Songs and the Bible each have their own theme; a tick marks the one in use.
    let use_for = |what: Desk| {
        let m = id.clone();
        let on = main_theme_for(s, what) == id;
        let (key, name, press): (_, _, fn(&mut AppState, &str)) = match what {
            Desk::Bible => ("theme-use", "Bible", use_on_main),
            Desk::Songs => ("theme-use-songs", "Songs", use_for_songs),
        };
        let label = if on { name.to_owned() } else { format!("Use for {}", if what == Desk::Songs { "songs" } else { name }) };
        let output = s.outputs.settings.main_for(what).map(|o| o.name.clone()).unwrap_or_default();
        let b = button(Some(&label), on.then_some(&icons::CHECK), Variant::Neutral, Size::Regular)
            .key(key)
            .grow(1.0)
            .flex_basis(0.0)
            .justify_center()
            .label(if on { format!("In use for {name}") } else { label.clone() })
            .help(format!("{name} on {output}"))
            .on_press(move |s: &mut AppState| press(s, &m));
        if on { b.inert() } else { b }
    };
    let actions = row()
        .gap(sp::S2)
        .child(
            button(Some(if theme.builtin { "Edit a copy" } else { "Edit" }), Some(&icons::PENCIL), Variant::Primary, Size::Regular)
                .key("theme-edit")
                .grow(1.0)
                .flex_basis(0.0)
                .justify_center()
                .on_press(move |s: &mut AppState| edit(s, &e)),
        )
        .child(use_for(Desk::Bible))
        .child(use_for(Desk::Songs));

    let fact = |name: &str, value: String| {
        row()
            .h(FACT)
            .gap(sp::S3)
            .items_center()
            .child(text(name.to_owned()).font(ty::META).color(t.mute).w(88.0))
            .child(text(value).font(ty::META).color(t.soft).grow(1.0).min_w(0.0).truncate())
    };
    let font = theme.primary.family.clone().unwrap_or_else(|| rhema_program::fonts::DEFAULT.to_owned());
    let background = match &theme.background {
        Background::Transparent => "None, for over a camera picture".to_owned(),
        _ => summary(theme, Part::Background),
    };
    let facts = col()
        .child(fact("Used by", if users.is_empty() { "No output".into() } else { listed(&users) }))
        .child(fact("Layout", summary(theme, Part::Layout)))
        .child(fact("Background", background))
        .child(fact("Verse font", format!("{font}, up to {} px", theme.primary.size.round())))
        .child(fact("Text box", summary(theme, Part::TextBox)));

    let small_btn = |label: &'static str, key: &'static str, glyph| button(Some(label), Some(glyph), Variant::Quiet, Size::Small).key(key).px(sp::S2);
    let (d, n, x, del) = (id.clone(), id.clone(), id.clone(), id.clone());
    let current = theme.name.clone();
    let rename = small_btn("Rename", "theme-rename-open", &icons::PENCIL).on_press(move |s: &mut AppState, tx: &mut Tx| {
        let mut edit = rune::TextEdit::new(current.clone());
        edit.set_selection(0, edit.text.len());
        s.themes.rename = Some(Rename { id: n.clone(), edit });
        tx.focus_when_shown("theme-rename", false);
    });
    let delete = small_btn("Delete", "theme-delete", &icons::TRASH).on_press(move |s: &mut AppState| ask_delete(s, &del));
    let only_own = |b: El| if theme.builtin { disabled(b) } else { b };
    let more = row()
        .justify_between()
        .mx(-sp::S2)
        .child(small_btn("Duplicate", "theme-duplicate", &icons::COPY).on_press(move |s: &mut AppState| duplicate(s, &d)))
        .child(only_own(rename))
        .child(small_btn("Export", "theme-export", &icons::EXPORT).on_press(move |s: &mut AppState, tx: &mut Tx| ask_export(s, &x, tx)))
        .child(only_own(delete));

    zone("theme-details").w(w).h(hgt).child(name).child(
        col()
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S4)
            .pb(sp::S3)
            .child(thumb(s, "detail-main".to_owned(), theme, 0, Sample::Short, inner, r::MD))
            .child(tiles.pt(sp::S3))
            .child(actions.pt(sp::S2))
            .child(facts.pt(sp::S3))
            .child(grow())
            .child(more),
    )
}

/// What New theme offers.
pub(super) fn new_menu() -> El {
    let t = &*NAVE;
    let item = |key: &'static str, name: &'static str, what: &'static str, glyph, lower: bool| {
        row()
            .key(key)
            .role("menuitem")
            .label(name)
            .focusable(true)
            .px(sp::S2)
            .py(sp::S2)
            .gap(sp::S3)
            .radius(r::SM)
            .items_center()
            .hover_fill(t.hover)
            .child(icon(glyph, sp::ICON).color(t.soft))
            .child(col().gap(1.0).child(text(name).font(ty::BASE_MEDIUM).color(t.ink)).child(text(what).font(ty::META).color(t.mute)))
            .on_press(move |s: &mut AppState| super::create(s, lower))
    };
    col()
        .role("menu")
        .label("New theme")
        .w(268.0)
        .padding(6.0)
        .gap(2.0)
        .child(item("new-full", "Full screen", "For the main screen", &icons::IMAGE, false))
        .child(item("new-lower", "Lower third", "Along the bottom, over a camera", &icons::LAYOUT, true))
}
