//! Changes the operator makes to outputs. One output is changed at a time; the service only
//! touches what differs, so the others keep running.

use rhema_core::{Action, Desk, OperatorVia, OutputId, OutputKind, OutputSpec};

use super::{Ask, Change};
use crate::data::DataRequest;
use crate::view::themes;
use crate::{AppState, dispatch};

/// The operator changed the settings: put them to work and save them.
pub(super) fn push(s: &mut AppState) {
    start(s);
    save_settings(s);
}

fn save_settings(s: &mut AppState) {
    s.services.effects.data(DataRequest::Outputs(s.outputs.settings.clone()));
}

/// Hand the settings to the service.
pub(super) fn start(s: &mut AppState) {
    // "Go live with nobody watching?" was asked about the outputs as they were (OUT-61).
    s.ui.confirm = None;
    let o = &mut s.outputs;
    if let Some(c) = &mut o.control {
        c.apply(&o.settings);
    }
    let main = o.settings.main_for(Desk::Bible).map(|m| m.theme.clone());
    s.services.effects.outputs_changed(&s.core, &s.outputs);
    super::count_parts(s);
    // The main output's theme is also the one voice, remote control and the gallery talk about.
    if let Some(theme) = main
        && theme != themes::main_theme_id(s)
        && let Some(t) = themes::find(s, &theme)
    {
        dispatch(s, Action::ThemeSet(t.name.clone()), OperatorVia::Ui);
    }
}

pub fn select(s: &mut AppState, id: OutputId) {
    let o = &mut s.outputs;
    o.selected = Some(id);
    let name = o.editing().map(|e| e.name.clone()).unwrap_or_default();
    let mut field = rune::TextEdit::default();
    field.text = name;
    o.name = field;
}

/// Change the output being edited. Nothing happens to the output until Save.
pub fn edit(s: &mut AppState, f: impl FnOnce(&mut OutputSpec)) {
    let o = &mut s.outputs;
    if let Some(mut spec) = o.editing().cloned() {
        f(&mut spec);
        if o.settings.get(spec.id) == Some(&spec) {
            o.drafts.remove(&spec.id);
        } else {
            o.drafts.insert(spec.id, spec);
        }
    }
}

/// Take the name being typed into the edit.
pub(super) fn sync_name(s: &mut AppState) -> bool {
    let typed = &s.outputs.name.text;
    let differs = s.outputs.editing().is_some_and(|e| e.name != *typed);
    if differs {
        let typed = typed.clone();
        edit(s, |e| e.name = typed);
    }
    differs
}

/// Choose a connected display for the output being edited.
pub fn choose_display(s: &mut AppState, index: usize) {
    if let Some(key) = s.outputs.displays.get(index).map(|d| d.key.clone()) {
        edit(s, |e| e.display = Some(key));
    }
}

pub fn cancel_edit(s: &mut AppState) {
    if let Some(id) = s.outputs.selected {
        s.outputs.drafts.remove(&id);
        select(s, id);
    }
}

/// Save the output being edited, after a question if the audience may notice.
pub fn save(s: &mut AppState) {
    sync_name(s);
    let Some(mut spec) = s.outputs.editing().cloned() else { return };
    spec.name = spec.name.trim().to_owned();
    if s.outputs.settings.problem(&spec).is_none() {
        request(s, Change::Save(spec));
    }
}

/// Add an output, turned off, and open it for editing.
pub fn add(s: &mut AppState, kind: OutputKind) {
    let id = s.outputs.settings.add(kind);
    pick_free_display(s, id);
    push(s);
    select(s, id);
}

pub fn duplicate(s: &mut AppState, id: OutputId) {
    if let Some(new) = s.outputs.settings.duplicate(id) {
        push(s);
        select(s, new);
    }
}

pub fn remove(s: &mut AppState, id: OutputId) {
    request(s, Change::Remove(id));
}

pub fn set_enabled(s: &mut AppState, id: OutputId, on: bool) {
    if s.outputs.settings.get(id).is_some_and(|o| o.enabled != on) {
        if on {
            pick_free_display(s, id);
        }
        request(s, Change::Enable(id, on));
    }
}

/// Start a failed output again; `None` = drawing itself.
pub fn retry(s: &mut AppState, id: Option<OutputId>) {
    if let Some(c) = &mut s.outputs.control {
        c.retry(id);
    }
}

/// Which output the Main output panel of this page shows (UI-82). Different ones on the two
/// pages keep the Bible and songs apart (OUT-67).
pub fn set_monitor(s: &mut AppState, id: OutputId) {
    s.outputs.menu_open = false;
    s.outputs.settings.set_monitor(s.outputs.desk, id);
    let o = &mut s.outputs;
    if let Some(c) = &mut o.control {
        c.apply(&o.settings);
    }
    save_settings(s);
    let name = |what| s.outputs.settings.monitored(what).map(|o| o.name.clone()).unwrap_or_default();
    if s.outputs.settings.page_of(id).is_some() {
        s.toast(format!("Verses go to {}, songs go to {}", name(Desk::Bible), name(Desk::Songs)));
    }
}

/// Turn off every screen output that covers the Rhema window (⇧Esc). `false` if none does.
pub fn uncover_desk(s: &mut AppState) -> bool {
    let covering: Vec<OutputId> = s.outputs.settings.outputs.iter().filter(|o| o.enabled && covers_desk(s, o)).map(|o| o.id).collect();
    for id in &covering {
        commit(s, Change::Enable(*id, false));
    }
    !covering.is_empty()
}

/// Whether this output is set to the display the Rhema window is on.
pub fn covers_desk(s: &AppState, spec: &OutputSpec) -> bool {
    spec.kind == OutputKind::Display && s.outputs.display_of(spec).is_some_and(|d| d.has_desk)
}

/// With one obvious choice, make it: a display without the Rhema window that no output uses.
fn pick_free_display(s: &mut AppState, id: OutputId) {
    let o = &mut s.outputs;
    let used = |k| o.settings.outputs.iter().any(|x| x.kind == OutputKind::Display && x.display.as_ref() == Some(k));
    let mut free = o.displays.iter().filter(|d| !d.has_desk && !used(&d.key));
    let (Some(d), None) = (free.next(), free.next()) else { return };
    let key = d.key.clone();
    if let Some(spec) = o.settings.get_mut(id)
        && spec.kind == OutputKind::Display
        && spec.display.is_none()
    {
        spec.display = Some(key);
    }
}

/// Apply a change, or ask first if the audience or the operator would notice.
fn request(s: &mut AppState, change: Change) {
    let o = &s.outputs;
    let (id, next) = match &change {
        Change::Save(spec) => (spec.id, Some(spec.clone())),
        Change::Remove(id) => (*id, None),
        Change::Enable(id, on) => (*id, o.settings.get(*id).map(|x| OutputSpec { enabled: *on, ..x.clone() })),
    };
    let Some(now) = o.settings.get(id).cloned() else { return };
    let interrupts = o.may_be_seen(id) && next.as_ref().is_none_or(|n| now.needs_restart(n));
    let stays_on = next.as_ref().is_some_and(|n| n.enabled);
    let newly_covers = next.as_ref().is_some_and(|n| n.enabled && covers_desk(s, n)) && !(now.enabled && covers_desk(s, &now));
    let name = &now.name;
    let ask = if newly_covers {
        Some(Ask {
            title: "Cover the Rhema window?".into(),
            detail: format!("“{name}” would fill the display this window is on. Press {} to turn it off again.", crate::keymap::shift!("Esc")),
            keep: "Cancel",
            go: "Cover it",
            then: change.clone(),
        })
    } else if interrupts && stays_on {
        Some(Ask {
            title: format!("Restart “{name}”?"),
            detail: "It is running. This change interrupts what the audience sees for a moment.".into(),
            keep: "Keep output",
            go: "Restart output",
            then: change.clone(),
        })
    } else if interrupts {
        Some(Ask {
            title: format!("Stop “{name}”?"),
            detail: "It is running. This may interrupt what the audience sees.".into(),
            keep: "Keep output",
            go: "Stop output",
            then: change.clone(),
        })
    } else {
        None
    };
    match ask {
        Some(a) => s.outputs.ask = Some(a),
        None => commit(s, change),
    }
}

/// The operator answered a question.
pub fn answer(s: &mut AppState, yes: bool) {
    if let Some(a) = s.outputs.ask.take()
        && yes
    {
        commit(s, a.then);
    }
}

fn commit(s: &mut AppState, change: Change) {
    match change {
        Change::Save(spec) => {
            s.outputs.drafts.remove(&spec.id);
            let id = spec.id;
            s.outputs.settings.put(spec);
            push(s);
            if s.outputs.selected == Some(id) {
                select(s, id);
            }
        }
        Change::Remove(id) => match s.outputs.settings.remove(id) {
            Ok(()) => {
                s.outputs.drafts.remove(&id);
                push(s);
                if s.outputs.selected == Some(id)
                    && let Some(m) = s.outputs.monitored().map(|m| m.id)
                {
                    select(s, m);
                }
            }
            Err(why) => s.toast(why),
        },
        Change::Enable(id, on) => {
            if let Some(o) = s.outputs.settings.get_mut(id) {
                o.enabled = on;
            }
            if let Some(d) = s.outputs.drafts.get_mut(&id) {
                d.enabled = on;
            }
            push(s);
        }
    }
}
