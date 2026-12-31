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
        if self.is_singing() {
            return Outcome::NoOp("following the singing");
        }
        let mut did = false;
        // Never move a Preview the operator chose after this detection was produced.
        if self.follow && self.preview_rev <= seen.preview {
            self.preview = Some(passage);
            did = true;
        }
        // SONG-101: a verse heard during a song is listed, but never replaces the slide.
        if self.auto && self.song_in_the_way() {
            return if did { Outcome::Applied } else { Outcome::NoOp("a song is on screen") };
        }
        if self.auto {
            // Auto re-armed after this was produced: wait for a new candidate.
            if seen.auto != self.auto_epoch {
                return if did { Outcome::Applied } else { Outcome::NoOp("Auto changed since") };
            }
            // Never override an operator decision made after this detection was produced.
            let now = if self.shows.apart() { self.live_of(Desk::Bible) } else { &self.live };
            if now.by_operator && now.rev > seen.live {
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
        if self.pages.rev == self.verse_rev() && self.verse().is_some() {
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
        // A song is on an output that shows both: the verse goes up there again with its next part.
        if self.shows.both && !self.live.is_verse() && let Some(verse) = self.verse().cloned() {
            self.commit(verse.content, true);
            self.pages = Pages { rev: self.verse_rev(), page, count };
        }
        self.pages.page = page;
        self.effects.push(Effect::Page { rev: self.verse_rev(), page });
        true
    }

    /// Begin what was just put on screen with a later part: the last one (`u16::MAX`) when stepping
    /// back through a passage, or the one that was on when it was cleared (OUT-08). How many parts
    /// there are is not known yet.
    pub(super) fn begin_at_page(&mut self, page: u16) {
        if page > 0 {
            self.pages = Pages { rev: self.verse_rev(), page, count: 0 };
            self.effects.push(Effect::Page { rev: self.verse_rev(), page });
        }
    }

    /// The step the outputs were last asked for. It may be past the end while an output that needs
    /// more parts is away, so that it is at the same part when it comes back.
    pub(super) fn page_asked(&self) -> u16 {
        if self.pages.rev == self.verse_rev() { self.pages.page } else { 0 }
    }

    /// The outputs counted the parts of what is Live, or an output came or went. Neither moves
    /// what any output shows.
    pub(super) fn count_pages(&mut self, count: u16) {
        let asked = self.page_asked();
        let page = if asked == u16::MAX { count.max(1) - 1 } else { asked };
        self.pages = Pages { rev: self.verse_rev(), page, count };
        if page != asked {
            self.effects.push(Effect::Page { rev: self.verse_rev(), page });
        }
    }

    /// A new revision of the same content, at the same part.
    fn renew(&mut self) {
        let (page, count) = (self.page_asked(), self.pages.count);
        let rev = self.next_rev();
        if let Some(o) = &mut self.other {
            o.rev = rev;
        }
        self.live.rev = self.next_rev();
        self.begin_at_page(page);
        if page > 0 {
            self.pages.count = count;
        }
    }

    /// What Preview would put on screen, for the Preview monitor. Never sent to an output.
    pub fn preview_content(&self, bible: &dyn VerseLookup) -> Option<LiveContent> {
        self.preview.and_then(|p| self.resolve(p, bible))
    }

    /// Re-resolve Live after a translation change (bumps the rev either way). If the Live verse
    /// is missing in the new primary, the screen keeps the old text and the operator is told.
    pub(super) fn rerender_live(&mut self, bible: &dyn VerseLookup) {
        let by_op = self.verse().is_some_and(|v| v.by_operator);
        match self.live_passage() {
            Some(p) => match self.resolve(p, bible) {
                Some(content) => self.replace(content, by_op),
                None => {
                    self.renew();
                    self.effects.push(Effect::Notice(format!(
                        "{p} is not in {}: the screen keeps the previous translation",
                        self.primary
                    )));
                }
            },
            // Song words do not depend on the Bible translation.
            None if self.live_song().is_some() => {}
            None => self.live.rev = self.next_rev(),
        }
    }

    pub(super) fn set_on_air(&mut self, on: bool, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        if on && !self.outputs_available && !confirmed {
            return Outcome::NeedsConfirm(CONFIRM_GO_LIVE);
        }
        self.on_air = on;
        if on {
            // Going on with no explicit Clear and no Live content seeds Live from Preview.
            let kept_clear = self.can_restore() || self.explicit_clear && !(self.shows.apart() && self.desk == Desk::Songs);
            if self.is_cleared() && !kept_clear {
                match self.desk {
                    Desk::Songs => {
                        if let Some(cue) = self.songs.preview_cue().cloned() {
                            self.show_song(Arc::new(cue));
                        }
                    }
                    Desk::Bible => {
                        if let Some(c) = self.preview.and_then(|p| self.resolve(p, bible)) {
                            self.commit(c, true);
                        }
                    }
                }
            }
        } else {
            // Hiding the screen is an operator decision a stale detection must not undo.
            self.renew();
            self.live.by_operator = true;
            if let Some(o) = &mut self.other {
                o.by_operator = true;
            }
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
                if !by_operator && self.song().is_some() {
                    // It leaves a song on the outputs that show both.
                    self.replace(content, by_operator);
                } else {
                    self.commit(content, by_operator);
                }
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

    /// Whether a verse put up by itself would take the place of a song.
    pub(super) fn song_in_the_way(&self) -> bool {
        self.song().is_some() && !self.shows.apart()
    }

    /// Put up a verse or a slide. It goes on every output that is for it; what the other page has
    /// up stays on those that show only that.
    pub(super) fn commit(&mut self, content: LiveContent, by_operator: bool) {
        let desk = if matches!(content, LiveContent::Song(_)) { Desk::Songs } else { Desk::Bible };
        let new = Live { rev: self.next_rev(), content, by_operator };
        let old = std::mem::replace(&mut self.live, new);
        if desk != self.shown {
            self.other = self.shows.alone(self.shown).then_some(old);
            self.shown = desk;
        }
        // What was cleared before this is over, unless it was on outputs this does not reach.
        let apart = self.shows.apart();
        if desk == Desk::Bible || !apart {
            self.verse_before = None;
            self.explicit_clear = false;
        }
        if desk == Desk::Songs || !apart {
            self.song_before = None;
        }
    }

    /// Change the verse or slide that is up, without putting it over what came after it.
    pub(super) fn replace(&mut self, content: LiveContent, by_operator: bool) {
        let desk = if matches!(content, LiveContent::Song(_)) { Desk::Songs } else { Desk::Bible };
        let rev = self.next_rev();
        match &mut self.other {
            Some(o) if desk != self.shown => {
                *o = Live { rev, content, by_operator };
                match desk {
                    Desk::Bible => (self.verse_before, self.explicit_clear) = (None, false),
                    Desk::Songs => self.song_before = None,
                }
            }
            _ => self.commit(content, by_operator),
        }
    }

    /// What Clear means now: the words of one page while the Bible and songs have outputs of their
    /// own, or `None` for everything (OUT-69). A remote control is on no page.
    fn clears(&self, everything: bool) -> Option<Desk> {
        (self.shows.apart() && !everything).then_some(self.desk)
    }

    /// Whether the words Clear would take off are off already.
    pub fn is_cleared(&self) -> bool {
        match self.clears(false) {
            Some(desk) => self.live_of(desk).is_cleared(),
            None => self.up().all(Live::is_cleared),
        }
    }

    /// Whether the Clear button is lit: words were on, and Clear took them off.
    pub fn shows_cleared(&self) -> bool {
        self.is_cleared() && self.clears(false).map_or(&self.live, |d| self.live_of(d)).rev.0 > 0
    }

    /// Whether the lit Clear button has something to bring back.
    pub fn can_restore(&self) -> bool {
        match self.clears(false) {
            Some(Desk::Bible) => self.verse_before.is_some(),
            Some(Desk::Songs) => self.song_before.is_some(),
            None => self.verse_before.is_some() || self.song_before.is_some(),
        }
    }

    pub(super) fn clear(&mut self, everything: bool) -> Outcome {
        let mode = LiveContent::Cleared(self.clear_mode);
        let done = |l: &Live| l.content == mode;
        let one = self.clears(everything);
        let already = match one {
            Some(d) => done(self.live_of(d)),
            None => done(&self.live) && self.up().all(Live::is_cleared),
        };
        if already {
            return Outcome::NoOp("already cleared");
        }
        let hits = |d: Desk| one.is_none_or(|o| o == d);
        let verse = self.live_passage().map(|p| (p, self.page_asked()));
        let song = self.live_song().cloned();
        // Changing only the clear mode keeps what was there before.
        if one.is_none() && (verse.is_some() || song.is_some()) && !self.shows.apart() {
            (self.verse_before, self.song_before) = (None, None);
        }
        if hits(Desk::Bible) {
            self.verse_before = verse.or(self.verse_before.take());
            self.explicit_clear = true;
        }
        if hits(Desk::Songs) && song.is_some() {
            self.song_before = song;
            self.songs.cleared_at = self.now;
        }
        let front = self.shown;
        if hits(front.other()) {
            let rev = self.next_rev();
            if let Some(o) = &mut self.other {
                *o = Live { rev, content: mode.clone(), by_operator: true };
            }
        }
        if hits(front) {
            self.live = Live { rev: self.next_rev(), content: mode, by_operator: true };
        }
        Outcome::Applied
    }

    /// Bring back what Clear took off, the newest last.
    pub(super) fn restore(&mut self, everything: bool, bible: &dyn VerseLookup) -> Outcome {
        let one = self.clears(everything);
        let hits = |d: Desk| one.is_none_or(|o| o == d);
        let verse = self.verse_before.filter(|_| hits(Desk::Bible));
        let song = self.song_before.clone().filter(|_| hits(Desk::Songs));
        let mut out = Outcome::NoOp("nothing was cleared");
        for desk in [self.shown.other(), self.shown] {
            match desk {
                Desk::Bible => {
                    let Some((p, page)) = verse else { continue };
                    out = self.present(p, true, bible);
                    if out == Outcome::Applied {
                        self.begin_at_page(page);
                    }
                }
                Desk::Songs => {
                    let Some(cue) = song.clone() else { continue };
                    self.show_song(cue);
                    out = Outcome::Applied;
                }
            }
        }
        out
    }
}
