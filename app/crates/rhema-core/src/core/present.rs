//! What reaches Live and Preview: detections, on-air, Present and translation changes.

use super::*;

impl Core {
    /// Follow × Auto (ARCH §4) plus operator-intent precedence.
    pub(super) fn detected(&mut self, passage: Passage, _kind: AutoKind, session: SessionRev, seen: Seen, bible: &dyn VerseLookup) -> Outcome {
        if session != self.session {
            return Outcome::NoOp("stale session");
        }
        if self.resolve(passage, bible).is_none() {
            return Outcome::NoOp("no verified text");
        }
        let mut did = false;
        // Never move a Preview the operator chose after this detection was produced.
        if self.follow && self.preview_rev <= seen.preview {
            self.preview = Some(passage);
            did = true;
        }
        if self.auto {
            // Auto re-armed after this was produced: wait for a new candidate.
            if seen.auto != self.auto_epoch {
                return if did { Outcome::Applied } else { Outcome::NoOp("Auto changed since") };
            }
            // Never override an operator decision made after this detection was produced.
            if self.live.by_operator && self.live.rev > seen.live {
                return if did { Outcome::Applied } else { Outcome::NoOp("operator acted since") };
            }
            if self.live_passage() != Some(passage) {
                self.present(passage, false, bible);
                did = true;
            }
        }
        if did { Outcome::Applied } else { Outcome::NoOp("Follow and Auto are off") }
    }

    /// The step shared by every output, and how many there are: as many as the output that splits
    /// what is Live into the most parts (OUT-08). 0-based; one until they have been counted.
    pub fn live_page(&self) -> (u16, u16) {
        if self.pages.rev == self.live.rev && self.live_passage().is_some() {
            let count = self.pages.count.max(1);
            (self.pages.page.min(count - 1), count)
        } else {
            (0, 1)
        }
    }

    /// Next / Previous go through the pages of a long verse before leaving it (OUT-08, UI-96).
    /// `false` when there is no further page that way.
    pub(super) fn step_page(&mut self, forward: bool) -> bool {
        let (page, count) = self.live_page();
        let to = if forward { page.checked_add(1).filter(|p| *p < count) } else { page.checked_sub(1) };
        let Some(page) = to else { return false };
        self.pages.page = page;
        self.effects.push(Effect::Page { rev: self.live.rev, page });
        true
    }

    /// Begin what was just put on screen with its last part: stepping back through a passage
    /// reads it in reverse (OUT-08). How many parts there are is not known yet.
    pub(super) fn begin_at_last_page(&mut self) {
        self.pages = Pages { rev: self.live.rev, page: u16::MAX, count: 0 };
        self.effects.push(Effect::Page { rev: self.live.rev, page: u16::MAX });
    }

    /// The outputs counted the parts of what is Live, or an output came or went.
    pub(super) fn count_pages(&mut self, count: u16) {
        let was = if self.pages.rev == self.live.rev { self.pages.page } else { 0 };
        self.pages = Pages { rev: self.live.rev, page: was, count };
        self.pages.page = self.live_page().0;
        if self.pages.page != was {
            self.effects.push(Effect::Page { rev: self.live.rev, page: self.pages.page });
        }
    }

    /// What Preview would put on screen, for the Preview monitor. Never sent to an output.
    pub fn preview_content(&self, bible: &dyn VerseLookup) -> Option<LiveContent> {
        self.preview.and_then(|p| self.resolve(p, bible))
    }

    /// Re-resolve Live after a translation change (bumps the rev either way). If the Live verse
    /// is missing in the new primary, the screen keeps the old text and the operator is told.
    pub(super) fn rerender_live(&mut self, bible: &dyn VerseLookup) {
        let by_op = self.live.by_operator;
        match self.live_passage() {
            Some(p) => match self.resolve(p, bible) {
                Some(content) => self.commit(content, by_op),
                None => {
                    self.live.rev = PresentRev(self.live.rev.0 + 1);
                    self.effects.push(Effect::Notice(format!(
                        "{p} is not in {}: the screen keeps the previous translation",
                        self.primary
                    )));
                }
            },
            None => self.live.rev = PresentRev(self.live.rev.0 + 1),
        }
    }

    pub(super) fn set_on_air(&mut self, on: bool, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        if on && !self.outputs_available && !confirmed {
            return Outcome::NeedsConfirm(CONFIRM_GO_LIVE);
        }
        self.on_air = on;
        if on {
            // Going on with no explicit Clear and no Live content seeds Live from Preview.
            if self.live_passage().is_none() && !self.explicit_clear
                && let Some(p) = self.preview
                    && let Some(c) = self.resolve(p, bible) {
                        self.commit(c, true);
                    }
        } else {
            // Hiding the screen is an operator decision a stale detection must not undo.
            self.live.rev = PresentRev(self.live.rev.0 + 1);
            self.live.by_operator = true;
        }
        Outcome::Applied
    }

    pub(super) fn set_preview(&mut self, p: Passage, bible: &dyn VerseLookup) -> Outcome {
        if self.resolve(p, bible).is_none() {
            return Outcome::Rejected(format!("{p} is not in {}", self.primary));
        }
        self.preview = Some(p);
        Outcome::Applied
    }

    pub(super) fn present(&mut self, p: Passage, by_operator: bool, bible: &dyn VerseLookup) -> Outcome {
        match self.resolve(p, bible) {
            Some(content) => {
                self.commit(content, by_operator);
                self.explicit_clear = false;
                self.before_clear = None;
                if by_operator {
                    // Showing a verse means seeing it: Black must not keep hiding it (UI-30a).
                    self.black = false;
                    // UI-13: what the operator puts on screen is also staged in Preview.
                    self.preview = Some(p);
                    self.preview_rev += 1;
                }
                Outcome::Applied
            }
            None => Outcome::Rejected(format!("{p} is not in {}", self.primary)),
        }
    }

    pub(super) fn commit(&mut self, content: LiveContent, by_operator: bool) {
        self.live = Live { rev: PresentRev(self.live.rev.0 + 1), content, by_operator };
    }

}
