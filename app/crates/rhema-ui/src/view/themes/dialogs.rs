//! Questions that must be answered first: unsaved changes, and deleting a theme.

use rune::{El, Tx, col, icon, row, text};

use super::super::widgets::{Size, Variant, button, grow};
use super::state::{Ask, Then};
use super::{answer_cancel, answer_delete, answer_leave, find, listed, used_by};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

pub(super) fn view(s: &AppState) -> Option<El> {
    let card = match s.themes.ask.as_ref()? {
        Ask::Leave(then) => leave(s, *then),
        Ask::Delete { id, to } => delete(s, id, to),
    };
    Some(
        col()
            .key("theme-ask")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(NAVE.scrim)
            .items_center()
            .justify_center()
            .child(card.modal_tx(false, |s: &mut AppState, tx: &mut Tx| answer_cancel(s, tx))),
    )
}

fn card(title: String, body: String) -> El {
    let t = &*NAVE;
    col()
        .role("dialog")
        .label(title.clone())
        .w(420.0)
        .padding(sp::S5)
        .gap(sp::S4)
        .radius(r::ZONE)
        .fill(t.raise)
        .child(col().gap(6.0).child(text(title).font(ty::ZONE_TITLE).color(t.ink).wrap()).child(text(body).font(ty::BASE).color(t.soft).wrap()))
}

fn cancel() -> El {
    button(Some("Cancel"), None, Variant::Quiet, Size::Regular).key("ask-cancel").on_press(|s: &mut AppState, tx: &mut Tx| answer_cancel(s, tx))
}

fn leave(s: &AppState, then: Then) -> El {
    let name = s.themes.builder.as_ref().map(|b| b.name.text.trim().to_owned()).unwrap_or_default();
    let title = if name.is_empty() { "Save this theme?".to_owned() } else { format!("Save changes to {name}?") };
    let body = match then {
        Then::Quit | Then::CloseWindow => "Your changes will be lost if you close Rhema without saving.",
        _ => "Your changes will be lost if you leave without saving.",
    };
    card(title, format!("{body} Outputs keep showing the last saved version.")).child(
        row()
            .gap(sp::S2)
            .child(button(Some("Discard"), None, Variant::Neutral, Size::Regular).key("ask-discard").on_press(|s: &mut AppState, tx: &mut Tx| answer_leave(s, false, tx)))
            .child(grow())
            .child(cancel())
            .child(button(Some("Save"), None, Variant::Primary, Size::Regular).key("ask-save").autofocus().on_press(|s: &mut AppState, tx: &mut Tx| answer_leave(s, true, tx))),
    )
}

fn delete(s: &AppState, id: &str, to: &str) -> El {
    let t = &*NAVE;
    let name = find(s, id).map(|t| t.name.clone()).unwrap_or_default();
    let users = used_by(s, id);
    let mut card = if users.is_empty() {
        card(format!("Delete {name}?"), "No output uses it. This can't be undone.".into())
    } else {
        let verb = if users.len() == 1 { "uses" } else { "use" };
        card(format!("Delete {name}?"), format!("{} {verb} this theme now and will change to the one you pick here. This can't be undone.", listed(&users)))
    };
    if !users.is_empty() {
        let others = s.services.themes.all();
        card = card.child(
            col().role("radiogroup").max_h(5.0 * h::STATE_ITEM).scroll(rune::ScrollSpec::default()).children(others.into_iter().filter(|o| o.id != id).map(|o| {
                let on = o.id == to;
                let pick = o.id.clone();
                let mut it = row()
                    .key(format!("ask-use-{}", o.id))
                    .role("radio")
                    .checked(on)
                    .label(o.name.clone())
                    .focusable(true)
                    .h(h::STATE_ITEM)
                    .px(sp::S2)
                    .radius(r::SM)
                    .items_center()
                    .child(text(o.name.clone()).font(ty::BASE_MEDIUM).color(if on { t.ink } else { t.soft }))
                    .child(grow())
                    .on_press(move |s: &mut AppState| {
                        if let Some(Ask::Delete { to, .. }) = &mut s.themes.ask {
                            *to = pick.clone();
                        }
                    });
                it = if on { it.fill(t.sel).child(icon(&icons::CHECK, sp::ICON).color(t.accent)) } else { it.hover_fill(t.well) };
                it
            })),
        );
    }
    // Orange, not red: red only ever means on air.
    let yes = row()
        .key("ask-delete")
        .role("button")
        .label("Delete")
        .focusable(true)
        .h(h::BUTTON)
        .px(13.0)
        .radius(r::MD)
        .items_center()
        .fill(t.danger)
        .hover(t.pressed)
        .child(text("Delete").font(ty::BASE_STRONG).color(t.accent_ink))
        .on_press(|s: &mut AppState| answer_delete(s));
    card.child(row().gap(sp::S2).child(grow()).child(cancel()).child(yes))
}
