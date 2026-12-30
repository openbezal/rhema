//! Holding a detection list still while the operator is choosing from it (UI-55, UI-60–62).
//!
//! Each section reports the pointer, a held press, keyboard focus and scrolling here; `Core` does the
//! holding, one list at a time. A list is released once the operator has been away for [`RELEASE_MS`].

use rhema_core::{Action, CardKind, Input, Millis, OperatorVia, Source};

use crate::{AppState, Product, apply};

/// How long after the operator leaves the section its waiting updates are applied (UI-61).
pub const RELEASE_MS: u64 = 1_500;

/// How the operator is using one detection section right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attention {
    pub pointer: bool,
    pub pressing: bool,
    pub focus: bool,
    /// When the list may be released; pushed forward by every use of the section.
    release_at: Millis,
}

impl Attention {
    fn engaged(&self) -> bool {
        self.pointer || self.pressing || self.focus
    }

    /// When a poll is needed to release the list, if it is only waiting for time to pass.
    pub(crate) fn release_due(&self) -> Option<Millis> {
        (!self.engaged()).then_some(self.release_at)
    }
}

/// [`Attention`] for each detection section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sections {
    direct: Attention,
    paraphrases: Attention,
}

impl Sections {
    pub(crate) fn of(&self, section: CardKind) -> &Attention {
        match section {
            CardKind::Direct => &self.direct,
            CardKind::Paraphrase => &self.paraphrases,
        }
    }

    fn of_mut(&mut self, section: CardKind) -> &mut Attention {
        match section {
            CardKind::Direct => &mut self.direct,
            CardKind::Paraphrase => &mut self.paraphrases,
        }
    }
}

pub(crate) const SECTIONS: [CardKind; 2] = [CardKind::Direct, CardKind::Paraphrase];

pub(crate) fn is_held(s: &AppState, section: CardKind) -> bool {
    match section {
        CardKind::Direct => s.core.feeds.direct_frozen,
        CardKind::Paraphrase => s.core.feeds.paraphrases_frozen,
    }
}

/// When a held list that is only waiting for time to pass should next be looked at.
pub(crate) fn next_release(s: &AppState) -> Option<Millis> {
    SECTIONS.into_iter().filter(|&k| is_held(s, k)).filter_map(|k| s.ui.attention.of(k).release_due()).min()
}

/// The operator used, entered or left the section.
pub(crate) fn note(s: &mut AppState, section: CardKind, change: impl FnOnce(&mut Attention)) {
    let release_at = s.now.plus(RELEASE_MS);
    let a = s.ui.attention.of_mut(section);
    change(a);
    a.release_at = release_at;
    sync(s);
}

/// Bring `Core` in line with [`Attention`]. Called on every change and from `poll`.
pub(crate) fn sync(s: &mut AppState) -> bool {
    let mut changed = false;
    for section in SECTIONS {
        let on_screen = s.ui.product == Product::Bible;
        let a = s.ui.attention.of_mut(section);
        if !on_screen {
            // Nothing will report the pointer or focus leaving a section that is not drawn.
            *a = Attention { release_at: a.release_at, ..Attention::default() };
        }
        let hold = a.engaged() || s.now < a.release_at;
        if hold == is_held(s, section) {
            continue;
        }
        let action = match section {
            CardKind::Direct => Action::DirectFreeze(hold),
            CardKind::Paraphrase => Action::ParaphrasesFreeze(hold),
        };
        apply(s, Input::Action { action, source: Source::Operator(OperatorVia::Ui) });
        changed = true;
    }
    changed
}
