//! Settings' building blocks: groups, rows, sliders with a typed box, choices and switches.

use rune::{Cursor, Drag, El, Shadow, Tx, col, el, icon, row, text, text_input};

use super::super::widgets::grow;
use crate::settings::{self, Typing};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

const KNOB: f32 = 12.0;
const BOX_W: f32 = 72.0;

/// Two equal zones side by side fill `room`.
pub fn half(room: f32) -> f32 {
    ((room - sp::S2) / 2.0).floor()
}

/// A zone's content under its header, scrolling when the window is small.
pub fn body(key: &str) -> El {
    col()
        .key(key.to_owned())
        .px(sp::S4)
        .pb(sp::S4)
        .gap(sp::S5)
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
}

/// Settings that belong together, under a small title.
pub fn group(title: &str, rows: impl IntoIterator<Item = El>) -> El {
    col()
        .key(title.to_owned())
        .gap(sp::S3)
        .child(
            text(title.to_owned())
                .font(ty::META_STRONG)
                .color(NAVE.mute)
                .role("heading"),
        )
        .children(rows)
}

pub fn note(s: impl Into<String>) -> El {
    text(s.into()).font(ty::META).color(NAVE.mute).wrap()
}

/// A note with a dot in the colour of how serious it is.
pub fn state_line(c: rune::Color, s: impl Into<String>) -> El {
    row()
        .gap(sp::S2)
        .child(
            col()
                .h(17.0)
                .justify_center()
                .child(super::super::widgets::dot(7.0, c)),
        )
        .child(
            text(s.into())
                .font(ty::META)
                .color(NAVE.soft)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

/// Name and explanation at the left, the control at the right edge.
pub fn setting(name: &str, about: &str, control: El) -> El {
    let t = &*NAVE;
    let mut words = col()
        .gap(2.0)
        .grow(1.0)
        .min_w(0.0)
        .child(text(name.to_owned()).font(ty::BASE_MEDIUM).color(t.ink));
    if !about.is_empty() {
        words = words.child(note(about));
    }
    row()
        .key(name.to_owned())
        .gap(sp::S4)
        .items_center()
        .min_h(h::STATE_ITEM)
        .child(words)
        .child(control)
}

/// A setting that is on or off. The whole row is the switch.
pub fn toggle(
    key: &str,
    name: &str,
    about: &str,
    on: bool,
    set: impl Fn(&mut AppState, bool) + 'static,
) -> El {
    let t = &*NAVE;
    let track = el()
        .size(28.0, 16.0)
        .radius(8.0)
        .fill(if on { t.accent } else { t.raise })
        .child(
            el().size(12.0, 12.0)
                .radius(6.0)
                .fill(if on { t.accent_ink } else { t.soft })
                .absolute(if on { 14.0 } else { 2.0 }, 2.0),
        );
    setting(name, about, track)
        .key(key.to_owned())
        .role("switch")
        .label(name.to_owned())
        .checked(on)
        .focusable(true)
        .on_press(move |s: &mut AppState| set(s, !on))
}

/// A segmented choice.
pub fn segments<T: Copy + PartialEq + 'static>(
    id: &str,
    current: T,
    choices: &[(T, &'static str)],
    press: impl Fn(&mut AppState, T) + Clone + 'static,
) -> El {
    let t = &*NAVE;
    row()
        .role("radiogroup")
        .padding(2.0)
        .gap(2.0)
        .radius(r::SM + 2.0)
        .fill(t.well)
        .children(choices.iter().enumerate().map(|(i, &(value, label))| {
            let on = value == current;
            let press = press.clone();
            let it = row()
                .key(format!("{id}-{i}"))
                .role("radio")
                .checked(on)
                .label(label)
                .focusable(true)
                .px(sp::S3)
                .h(h::BUTTON_SMALL - 4.0)
                .radius(r::SM)
                .items_center()
                .justify_center()
                .hover_group()
                .child(
                    text(label)
                        .font(ty::SMALL_BUTTON)
                        .color(if on { t.ink } else { t.mute })
                        .group_color(if on { t.ink } else { t.soft }),
                )
                .on_press(move |s: &mut AppState| press(s, value));
            if on {
                it.fill(t.raise).box_shadow(Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 2.0,
                    spread: 0.0,
                    color: t.seg_shadow,
                    inset: false,
                })
            } else {
                it
            }
        }))
}

/// One line of a list with a single choice: name, a quieter word after it, and a check.
pub fn choice(key: String, name: &str, more: &str, end: Option<El>, on: bool) -> El {
    let c = if on { NAVE.ink } else { NAVE.soft };
    choice_named(key, name, text(name.to_owned()).font(ty::BASE_MEDIUM).color(c).truncate(), more, end, on)
}

/// Room for a translation's code, so the titles after them line up.
const CODE_W: f32 = 44.0;

/// A translation: its code in a column of its own, then its title.
pub fn code_choice(key: String, code: &str, title: &str, on: bool) -> El {
    let c = if on { NAVE.ink } else { NAVE.soft };
    let name = row().min_w(CODE_W).child(text(code.to_owned()).font(ty::BASE_MEDIUM).color(c));
    choice_named(key, code, name, title, None, on)
}

fn choice_named(key: String, label: &str, name: El, more: &str, end: Option<El>, on: bool) -> El {
    let t = &*NAVE;
    let mut it = row()
        .key(key)
        .role("radio")
        .checked(on)
        .label(label.to_owned())
        .focusable(true)
        .min_h(h::BUTTON)
        .px(10.0)
        .gap(sp::S2)
        .radius(r::SM)
        .items_center()
        .child(name);
    if !more.is_empty() {
        it = it.child(
            text(more.to_owned())
                .font(ty::META)
                .color(t.mute)
                .truncate()
                .min_w(0.0),
        );
    }
    it = it.child(grow());
    if let Some(e) = end {
        it = it.child(e);
    }
    if on {
        it.fill(t.sel)
            .child(icon(&icons::CHECK, sp::ICON).color(t.accent))
    } else {
        it.hover_fill(t.well)
    }
}

/// A list of [`choice`]s; its rows' text lines up with everything else in the zone.
pub fn choices(rows: impl IntoIterator<Item = El>) -> El {
    col().role("radiogroup").mx(-10.0).gap(2.0).children(rows)
}

/// A number the operator slides or types.
pub struct Number {
    pub id: &'static str,
    pub name: &'static str,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    /// As shown, with its unit.
    pub shown: String,
}

fn typed<'a>(s: &'a AppState, id: &str) -> Option<&'a Typing> {
    s.ui.settings.typing.as_ref().filter(|t| t.id == id)
}

/// A box that shows `shown` and turns into a field when pressed. `start` is what can be edited.
pub fn typed_box(
    s: &AppState,
    id: &'static str,
    name: &str,
    shown: &str,
    start: String,
    w: f32,
) -> El {
    let t = &*NAVE;
    let shell = row()
        .w(w)
        .h(h::BUTTON_SMALL)
        .radius(r::SM)
        .px(sp::S2)
        .items_center();
    let input = format!("{id}-input");
    if let Some(f) = typed(s, id) {
        return shell.fill(t.raise).border(1.0, t.accent).child(
            text_input(&f.edit, ty::META)
                .key(input)
                .label(name.to_owned())
                .single_line()
                .color(t.ink)
                .grow(1.0)
                .on_edit_opt(|s: &mut AppState| s.ui.settings.typing.as_mut().map(|t| &mut t.edit))
                .on_submit(|s: &mut AppState, tx: &mut Tx| {
                    settings::commit(s);
                    tx.blur();
                })
                .on_focus_lost(move |s: &mut AppState, _: &mut Tx| {
                    // Pressing another box has already replaced the field being edited.
                    if typed(s, id).is_some() {
                        settings::commit(s);
                    }
                }),
        );
    }
    shell
        .key(id)
        .role("button")
        .label(format!("{name}: {shown}"))
        .focusable(true)
        .fill(t.well)
        .hover_fill(t.hover)
        .cursor(Cursor::Text)
        .child(
            text(shown.to_owned())
                .font(ty::META)
                .color(t.ink)
                .truncate(),
        )
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            settings::begin_typing(s, id, &start);
            tx.focus_when_shown(input.clone(), false);
        })
}

/// A slider as wide as its row, and the number in a box that can be typed in.
pub fn slider(s: &AppState, n: Number) -> El {
    let t = &*NAVE;
    let at = ((n.value - n.min) / (n.max - n.min)).clamp(0.0, 1.0);
    let (id, min, max) = (n.id, n.min, n.max);
    let track = row()
        .key(format!("{id}-slider"))
        .role("slider")
        .label(n.name)
        .grow(1.0)
        .min_w(0.0)
        .h(h::BUTTON_SMALL)
        .items_center()
        .cursor(Cursor::Pointer)
        // The knob's centre runs from KNOB/2 to width - KNOB/2; growing spacers place it.
        .child(
            el().h(4.0)
                .grow(at.max(0.0001))
                .min_w(0.0)
                .radius(2.0)
                .fill(t.accent),
        )
        .child(el().size(KNOB, KNOB).radius(KNOB / 2.0).fill(t.ink))
        .child(
            el().h(4.0)
                .grow((1.0 - at).max(0.0001))
                .min_w(0.0)
                .radius(2.0)
                .fill(t.raise),
        )
        .instant_changes()
        .on_drag(move |s: &mut AppState, d: &mut Drag, _: &mut Tx| {
            let v = ((d.x - KNOB / 2.0) / (d.w - KNOB).max(1.0)).clamp(0.0, 1.0);
            settings::set_number(s, id, (min + v * (max - min)).round());
        });
    let start = n
        .shown
        .trim_end_matches(|c: char| !c.is_ascii_digit())
        .trim_start_matches('+')
        .replace('−', "-");
    row()
        .gap(sp::S3)
        .items_center()
        .child(track)
        .child(typed_box(s, id, n.name, &n.shown, start, BOX_W))
}

/// Name and explanation above a slider.
pub fn sliding(s: &AppState, about: &str, n: Number) -> El {
    let t = &*NAVE;
    col()
        .gap(2.0)
        .child(text(n.name).font(ty::BASE_MEDIUM).color(t.ink))
        .child(note(about))
        .child(slider(s, n))
}
