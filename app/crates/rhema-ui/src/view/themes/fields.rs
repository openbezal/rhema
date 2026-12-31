//! The property panel's controls: number rows with a slider and a typed box, segmented choices,
//! switches and colour rows. Each edits the draft; a drag on one is a single undo step.

use std::rc::Rc;

use rhema_program::Theme;
use rune::{Color, Cursor, Drag, El, Icon, Phase, Shadow, TextEdit, Tx, el, icon, row, text, text_input};

use super::super::widgets::grow;
use super::state::{Builder, ColorField, FieldEdit, Menu, ThemesState, Typed};
use super::{color, edit_draft};
use crate::AppState;
use crate::theme::{NAVE, h, r, sp, ty};

const LABEL_W: f32 = 96.0;
const VALUE_W: f32 = 60.0;
const KNOB: f32 = 12.0;

pub(super) type Set = Rc<dyn Fn(&mut Theme, f32)>;

/// A number the panel can change, in the units shown to the operator.
pub(super) struct Num {
    pub id: String,
    pub label: &'static str,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub unit: &'static str,
    pub set: Set,
}

pub(super) fn num(id: impl Into<String>, label: &'static str, value: f32, (min, max, step): (f32, f32, f32), unit: &'static str, set: impl Fn(&mut Theme, f32) + 'static) -> Num {
    Num { id: id.into(), label, value, min, max, step, unit, set: Rc::new(set) }
}

fn shown(v: f32, step: f32) -> String {
    if step < 0.1 {
        format!("{v:.2}")
    } else if step < 1.0 {
        format!("{v:.1}")
    } else {
        // Never "-0".
        format!("{}", v.round() as i32)
    }
}

/// Apply what is being typed, if anything. Text that isn't a value is dropped.
pub(super) fn commit(s: &mut AppState) {
    let Some(b) = &mut s.themes.builder else { return };
    if let Some(f) = b.field.take() {
        let typed = f.edit.text.trim().to_owned();
        b.edit("", |t| (f.commit)(t, &typed));
        let draft = b.draft().clone();
        if let Some(Menu::Color { target, hsv }) = &mut s.themes.menu
            && let Some(c) = target.get(&draft)
        {
            *hsv = color::to_hsv(c, *hsv);
        }
    }
}

/// A box that shows `value` and turns into a text field when pressed.
fn typed_box(b: &Builder, id: String, label: &str, value: String, w: f32, commit_text: Typed) -> El {
    let t = &*NAVE;
    let key = format!("value-{id}");
    let shell = row().w(w).h(h::BUTTON_SMALL).radius(r::SM).px(sp::S2).items_center();
    if let Some(f) = b.field.as_ref().filter(|f| f.id == id) {
        let lost = id.clone();
        return shell.fill(t.raise).border(1.0, t.accent).child(
            text_input(&f.edit, ty::META)
                .key(format!("{key}-input"))
                .label(label.to_owned())
                .single_line()
                .color(t.ink)
                .grow(1.0)
                .on_edit_opt(|s: &mut AppState| s.themes.builder.as_mut()?.field.as_mut().map(|f| &mut f.edit))
                .on_submit(|s: &mut AppState, tx: &mut Tx| {
                    commit(s);
                    tx.blur();
                })
                .on_focus_lost(move |s: &mut AppState, _: &mut Tx| {
                    // Moving to another box has already replaced the field being edited.
                    if s.themes.builder.as_ref().and_then(|b| b.field.as_ref()).is_some_and(|f| f.id == lost) {
                        commit(s);
                    }
                }),
        );
    }
    let start = value.trim_end_matches(['%', '°', ' ']).trim_end_matches(" px").trim_end_matches(" s").to_owned();
    let input = format!("{key}-input");
    shell
        .key(key)
        .role("button")
        .label(format!("{label}: {value}"))
        .focusable(true)
        .fill(t.well)
        .hover_fill(t.hover)
        .cursor(Cursor::Text)
        .child(text(value).font(ty::META).color(t.ink).truncate())
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            commit(s);
            if let Some(b) = &mut s.themes.builder {
                let mut edit = TextEdit::new(start.clone());
                edit.set_selection(0, edit.text.len());
                b.field = Some(FieldEdit { id: id.clone(), edit, commit: commit_text.clone() });
                tx.focus_when_shown(input.clone(), false);
            }
        })
}

fn number_box(b: &Builder, n: &Num, w: f32) -> El {
    let (min, max, set) = (n.min, n.max, n.set.clone());
    let commit = Rc::new(move |t: &mut Theme, typed: &str| {
        let clean: String = typed.replace(',', ".").chars().filter(|c| c.is_ascii_digit() || ".-".contains(*c)).collect();
        if let Ok(v) = clean.parse::<f32>() {
            set(t, v.clamp(min, max));
        }
    });
    let unit = if n.unit.is_empty() || n.unit == "%" || n.unit == "°" { n.unit.to_owned() } else { format!(" {}", n.unit) };
    typed_box(b, n.id.clone(), n.label, format!("{}{unit}", shown(n.value, n.step)), w, commit)
}

fn label(s: &str) -> El {
    text(s.to_owned()).font(ty::META).color(NAVE.soft).truncate()
}

/// A slider filling its row. `at` is 0–1; `set` receives 0–1.
fn slider(key: String, name: &str, at: f32, group: String, set: impl Fn(&mut Theme, f32) + 'static) -> El {
    let t = &*NAVE;
    let at = at.clamp(0.0, 1.0);
    row()
        .key(key)
        .role("slider")
        .label(name.to_owned())
        .grow(1.0)
        .min_w(0.0)
        .h(h::BUTTON_SMALL)
        .items_center()
        .cursor(Cursor::Pointer)
        // The knob's centre runs from KNOB/2 to width - KNOB/2; growing spacers place it.
        .child(el().h(4.0).grow(at.max(0.0001)).min_w(0.0).radius(2.0).fill(t.accent))
        .child(el().size(KNOB, KNOB).radius(KNOB / 2.0).fill(t.ink))
        .child(el().h(4.0).grow((1.0 - at).max(0.0001)).min_w(0.0).radius(2.0).fill(t.raise))
        .instant_changes()
        .on_drag(move |s: &mut AppState, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                commit(s);
            }
            let v = ((d.x - KNOB / 2.0) / (d.w - KNOB).max(1.0)).clamp(0.0, 1.0);
            edit_draft(s, &group, |t| set(t, v));
            if d.phase == Phase::Up
                && let Some(b) = &mut s.themes.builder
            {
                b.end_group();
            }
        })
}

/// Label, slider and typed value.
pub(super) fn number(b: &Builder, n: Num) -> El {
    let (min, max, step, set) = (n.min, n.max, n.step, n.set.clone());
    let at = (n.value - min) / (max - min);
    row()
        .h(h::STATE_ITEM)
        .gap(sp::S2)
        .items_center()
        .child(label(n.label).w(LABEL_W))
        .child(slider(format!("slider-{}", n.id), n.label, at, n.id.clone(), move |t, v| set(t, ((min + v * (max - min)) / step).round() * step)))
        .child(number_box(b, &n, VALUE_W))
}

/// Several small numbers side by side, each under its label.
pub(super) fn numbers(b: &Builder, width: f32, ns: Vec<Num>) -> El {
    let w = (width - sp::S2 * (ns.len() as f32 - 1.0)) / ns.len() as f32;
    row().gap(sp::S2).children(ns.iter().map(|n| rune::col().w(w).gap(sp::S1).child(label(n.label)).child(number_box(b, n, w))))
}

/// One choice of a segmented control.
pub(super) struct Choice<T> {
    pub value: T,
    pub key: &'static str,
    pub label: &'static str,
    pub glyph: Option<&'static Icon>,
}

pub(super) fn choice<T>(value: T, key: &'static str, label: &'static str) -> Choice<T> {
    Choice { value, key, label, glyph: None }
}
pub(super) fn glyph<T>(value: T, key: &'static str, label: &'static str, g: &'static Icon) -> Choice<T> {
    Choice { value, key, label, glyph: Some(g) }
}

/// A segmented control as wide as its row. `press` gets the chosen value.
pub(super) fn segments<T: Copy + PartialEq + 'static>(id: &str, current: Option<T>, choices: Vec<Choice<T>>, press: impl Fn(&mut AppState, T) + Clone + 'static) -> El {
    let t = &*NAVE;
    row()
        .role("radiogroup")
        .grow(1.0)
        .padding(2.0)
        .gap(2.0)
        .radius(r::SM + 2.0)
        .fill(t.well)
        .children(choices.into_iter().map(|c| {
            let on = current == Some(c.value);
            let press = press.clone();
            let mut it = row()
                .key(format!("{id}-{}", c.key))
                .role("radio")
                .checked(on)
                .label(c.label)
                .focusable(true)
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .h(h::BUTTON_SMALL - 4.0)
                .radius(r::SM)
                .items_center()
                .justify_center()
                .hover_group();
            let fg = if on { t.ink } else { t.mute };
            it = match c.glyph {
                Some(g) => it.help(c.label).child(icon(g, sp::ICON).color(fg).group_color(if on { t.ink } else { t.soft })),
                None => it.child(text(c.label).font(ty::SMALL_BUTTON).color(fg).group_color(if on { t.ink } else { t.soft }).truncate()),
            };
            if on {
                it = it.fill(t.raise).box_shadow(Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: t.seg_shadow, inset: false });
            }
            it.on_press(move |s: &mut AppState| {
                commit(s);
                press(s, c.value);
            })
        }))
}

/// A label with any control filling the rest of the row.
pub(super) fn labelled(name: &str, control: El) -> El {
    row().h(h::STATE_ITEM).gap(sp::S2).items_center().child(label(name).w(LABEL_W)).child(control)
}

/// A row that switches something on or off.
pub(super) fn toggle(id: &str, name: &str, on: bool, set: impl Fn(&mut Theme, bool) + 'static) -> El {
    let t = &*NAVE;
    row()
        .key(id.to_owned())
        .role("switch")
        .label(name.to_owned())
        .checked(on)
        .focusable(true)
        .h(h::STATE_ITEM)
        .items_center()
        .hover_group()
        .child(text(name.to_owned()).font(ty::META).color(if on { t.ink } else { t.soft }).group_color(t.ink))
        .child(grow())
        .child(track(on))
        .on_press(move |s: &mut AppState| {
            commit(s);
            edit_draft(s, "", |t| set(t, !on));
        })
}

fn track(on: bool) -> El {
    let t = &*NAVE;
    el().size(28.0, 16.0).radius(8.0).fill(if on { t.accent } else { t.raise }).child(
        el().size(12.0, 12.0).radius(6.0).fill(if on { t.accent_ink } else { t.soft }).absolute(if on { 14.0 } else { 2.0 }, 2.0),
    )
}

/// A square of colour, over light and dark halves when it is see-through.
pub(super) fn swatch(c: Color, see_through: bool, size: f32) -> El {
    let mut s = el().size(size, size).radius(r::XS).clip_rounded(r::XS).border(1.0, NAVE.highlight);
    if see_through {
        s = s
            .child(el().absolute(0.0, 0.0).size(size / 2.0, size).fill(Color::WHITE))
            .child(el().absolute(size / 2.0, 0.0).size(size / 2.0, size).fill(Color::BLACK));
    }
    s.child(el().absolute(0.0, 0.0).size(size, size).fill(c))
}

/// A colour: its swatch opens the picker, its code can be typed.
pub(super) fn color_row(s: &ThemesState, b: &Builder, name: &str, field: ColorField) -> El {
    let t = &*NAVE;
    let c = field.get(b.draft()).unwrap_or(b.draft().primary.color);
    let key = field.key();
    let open = matches!(&s.menu, Some(Menu::Color { target, .. }) if *target == field);
    let pick = row()
        .key(key.clone())
        .role("button")
        .label(format!("{name}: {}", color::hex(c)))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(h::BUTTON_SMALL)
        .pl(5.0)
        .pr(sp::S2)
        .gap(sp::S2)
        .radius(r::SM)
        .items_center()
        .fill(if open { t.hover } else { t.well })
        .hover_fill(t.hover)
        .child(swatch(c.to_color(), c.0[3] < 255, 18.0))
        .child(text(color::hex(c)).font(ty::META).color(t.ink))
        .child(grow())
        .on_press(move |s: &mut AppState| {
            commit(s);
            let hsv = color::to_hsv(c, [0.0, 0.0, 0.0]);
            s.themes.menu = (!open).then_some(Menu::Color { target: field, hsv });
        });
    let pick = if c.0[3] < 255 { pick.child(text(format!("{}%", (c.0[3] as f32 / 2.55).round())).font(ty::META).color(t.mute)) } else { pick };
    labelled(name, pick)
}

/// The typed colour code inside the picker.
pub(super) fn hex_box(b: &Builder, field: ColorField, w: f32) -> El {
    let c = field.get(b.draft()).unwrap_or(b.draft().primary.color);
    let commit = Rc::new(move |t: &mut Theme, typed: &str| {
        if let Some(c) = color::parse(typed, field.get(t).map_or(255, |c| c.0[3])) {
            field.set(t, c);
        }
    });
    typed_box(b, format!("{}-hex", field.key()), "Colour code", color::hex(c), w, commit)
}

/// The alpha slider and its typed box, for the picker.
pub(super) fn alpha_row(b: &Builder, field: ColorField) -> El {
    let c = field.get(b.draft()).unwrap_or(b.draft().primary.color);
    let set = move |t: &mut Theme, v: f32| {
        if let Some(mut c) = field.get(t) {
            c.0[3] = (v * 2.55).round() as u8;
            field.set(t, c);
        }
    };
    let n = num(format!("{}-alpha", field.key()), "Solid", c.0[3] as f32 / 2.55, (0.0, 100.0, 1.0), "%", set);
    let slide = n.set.clone();
    row()
        .h(h::BUTTON_SMALL)
        .gap(sp::S2)
        .items_center()
        .child(label("Solid").w(36.0))
        .child(slider(format!("slider-{}", n.id), "Solid", n.value / 100.0, n.id.clone(), move |t, v| slide(t, (v * 100.0).round())))
        .child(number_box(b, &n, 52.0))
}
