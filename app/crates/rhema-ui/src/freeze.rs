//! Holding the Paraphrases list still while the operator is choosing from it (UI-60–62).
//!
//! The section reports the pointer, a held press, keyboard focus and scrolling here; `Core` does the
//! holding. The list is released once the operator has been away for [`RELEASE_MS`].

use rhema_core::{Action, Input, Millis, OperatorVia, Source};

use crate::{AppState, Product, apply};

/// How long after the operator leaves the section its waiting updates are applied (UI-61).
pub const RELEASE_MS: u64 = 1_500;

/// How the operator is using the Paraphrases section right now.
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

/// The operator used, entered or left the section.
pub(crate) fn note(s: &mut AppState, change: impl FnOnce(&mut Attention)) {
    change(&mut s.ui.attention);
    s.ui.attention.release_at = s.now.plus(RELEASE_MS);
    sync(s);
}

/// Bring `Core` in line with [`Attention`]. Called on every change and from `poll`.
pub(crate) fn sync(s: &mut AppState) -> bool {
    if s.ui.product != Product::Bible {
        // The section is not on screen, so nothing will report the pointer or focus leaving it.
        s.ui.attention = Attention {
            release_at: s.ui.attention.release_at,
            ..Attention::default()
        };
    }
    let a = s.ui.attention;
    let hold = a.engaged() || s.now < a.release_at;
    if hold == s.core.feeds.paraphrases_frozen {
        return false;
    }
    apply(
        s,
        Input::Action {
            action: Action::ParaphrasesFreeze(hold),
            source: Source::Operator(OperatorVia::Ui),
        },
    );
    true
}
