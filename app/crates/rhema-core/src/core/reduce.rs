//! The action half of the reducer: one arm per [`Action`].

use super::*;

impl Core {
    pub(super) fn action(&mut self, action: Action, source: Source, bible: &dyn VerseLookup, confirmed: bool) -> Outcome {
        use Action::*;
        let op = source.is_operator();
        if !op {
            // CTL-05: automatic sources may only present (with Auto on) or browse (with Follow on).
            let presents = matches!(action, PresentPassage(_) | VerseNext | VersePrev | ChapterNext | ChapterPrev);
            let browses = matches!(action, PreviewSet(_) | PreviewNext | PreviewPrev);
            let allowed = (presents && self.auto) || (browses && self.follow) || matches!(action, TranslationSet(_));
            if !allowed {
                return Outcome::NoOp("automatic input is off for this");
            }
            if presents && self.live.by_operator && self.explicit_clear {
                return Outcome::NoOp("operator cleared the screen");
            }
            if (presents || browses) && self.is_singing() {
                return Outcome::NoOp("following the singing");
            }
            if presents && self.live_song().is_some() {
                return Outcome::NoOp("a song is on screen");
            }
        }
        match action {
            LiveToggle => self.set_on_air(!self.on_air, bible, confirmed),
            LiveSet(v) if v == self.on_air => Outcome::NoOp("already set"),
            LiveSet(v) => self.set_on_air(v, bible, confirmed),
            Black => {
                self.black = !self.black;
                Outcome::Applied
            }
            Clear => {
                if matches!(self.live.content, LiveContent::Cleared(m) if m == self.clear_mode) {
                    return Outcome::NoOp("already cleared");
                }
                // Changing only the clear mode keeps the verse that was there before.
                if let Some(p) = self.live_passage() {
                    self.before_clear = Some(BeforeClear::Passage(p));
                    self.before_clear_page = self.page_asked();
                } else if let Some(cue) = self.live_song() {
                    self.before_clear = Some(BeforeClear::Song(cue.clone()));
                    self.songs.cleared_at = self.now;
                }
                self.commit(LiveContent::Cleared(self.clear_mode), op);
                self.explicit_clear = true;
                Outcome::Applied
            }
            ClearModeSet(m) => {
                self.clear_mode = m;
                Outcome::Applied
            }
            PreviewSet(p) => {
                let out = self.set_preview(p, bible);
                if op && out == Outcome::Applied {
                    self.preview_rev += 1;
                }
                out
            }
            PreviewNext | PreviewPrev => {
                let Some(p) = self.preview else { return Outcome::NoOp("nothing in Preview") };
                let step = if action == PreviewNext { self.step_after(p.last(), bible) } else { self.step_before(p.first(), bible) };
                match step {
                    Some(r) => {
                        self.preview = Some(Passage::verse(r));
                        if op {
                            self.preview_rev += 1;
                        }
                        Outcome::Applied
                    }
                    None => Outcome::NoOp(if action == PreviewNext { "End of book" } else { "Start of book" }),
                }
            }
            PresentPreview if self.desk == Desk::Songs => self.present_song_preview(),
            PresentPreview => match self.preview {
                Some(p) => self.present(p, op, bible),
                None => Outcome::NoOp("nothing in Preview"),
            },
            PresentPassage(p) => self.present(p, op, bible),
            Restore => {
                let p = match self.before_clear.clone() {
                    None => return Outcome::NoOp("nothing was cleared"),
                    Some(BeforeClear::Song(cue)) => {
                        self.show_song(cue);
                        return Outcome::Applied;
                    }
                    Some(BeforeClear::Passage(p)) => p,
                };
                let page = self.before_clear_page;
                let out = self.present(p, op, bible);
                if out == Outcome::Applied {
                    self.begin_at_page(page);
                }
                out
            }
            // A spoken "next verse" means the verse, so only the operator steps through pages.
            VerseNext | VersePrev if op && self.step_page(action == VerseNext) => Outcome::Applied,
            VerseNext | VersePrev => {
                let from = self.live_passage().or(self.preview);
                let Some(p) = from else { return Outcome::NoOp("nothing to step from") };
                let step = if action == VerseNext { self.step_after(p.last(), bible) } else { self.step_before(p.first(), bible) };
                match step {
                    Some(r) => {
                        let out = self.present(Passage::verse(r), op, bible);
                        if out == Outcome::Applied && op && action == VersePrev {
                            self.begin_at_page(u16::MAX);
                        }
                        out
                    }
                    None => Outcome::NoOp(if action == VerseNext { "End of book" } else { "Start of book" }),
                }
            }
            ChapterNext | ChapterPrev => {
                let Some(p) = self.live_passage().or(self.preview) else { return Outcome::NoOp("nothing to step from") };
                let ch = if action == ChapterNext { p.chapter.checked_add(1) } else { p.chapter.checked_sub(1) };
                match ch.and_then(|c| PassageRef::new(p.book, c, 1)) {
                    Some(r) => self.present(Passage::verse(r), op, bible),
                    None => Outcome::NoOp("no such chapter"),
                }
            }
            QueueAdd => {
                let Some(p) = self.preview else { return Outcome::NoOp("nothing in Preview") };
                self.queue_add(p, QueueOrigin::Manual)
            }
            QueueNext | QueuePrev => self.queue_step(action == QueueNext, op, bible),
            QueueRemove(id) => {
                let Some(i) = self.queue.iter().position(|q| q.id == id) else { return Outcome::NoOp("no such row") };
                self.queue.remove(i);
                if self.queue_active == Some(id) {
                    // Stay in place: the next step goes to the row after the removed one.
                    self.queue_active = i.checked_sub(1).and_then(|j| self.queue.get(j)).map(|q| q.id);
                    if self.queue_active.is_none() {
                        self.queue_start = true;
                    }
                }
                Outcome::Applied
            }
            QueueClear if self.queue.is_empty() => Outcome::NoOp("queue is empty"),
            QueueClear => {
                self.queue.clear();
                self.queue_active = None;
                self.queue_start = false;
                Outcome::Applied
            }
            AutoSet(v) => {
                if self.auto != v {
                    self.auto = v;
                    self.auto_epoch += 1;
                }
                Outcome::Applied
            }
            AutoToggle => {
                self.auto = !self.auto;
                self.auto_epoch += 1;
                Outcome::Applied
            }
            FollowSet(v) => {
                self.follow = v;
                Outcome::Applied
            }
            FollowToggle => {
                self.follow = !self.follow;
                Outcome::Applied
            }
            TranslationSet(code) => {
                if !bible.has_translation(&code) {
                    return Outcome::Rejected(format!("{code} is not installed"));
                }
                if self.secondary.as_ref() == Some(&code) {
                    self.secondary = None;
                }
                self.primary = code;
                self.rerender_live(bible);
                Outcome::Applied
            }
            SecondarySet(code) => {
                if let Some(c) = &code {
                    if !bible.has_translation(c) {
                        return Outcome::Rejected(format!("{c} is not installed"));
                    }
                    if *c == self.primary {
                        return Outcome::Rejected("secondary must differ from primary".into());
                    }
                }
                self.secondary = code;
                self.rerender_live(bible);
                Outcome::Applied
            }
            OutputFade(v) => {
                let v = v.min(1000);
                if v == self.fade {
                    return Outcome::NoOp("already set");
                }
                self.fade = v;
                self.effects.push(Effect::Fade(v));
                Outcome::Applied
            }
            PresentDetection(n) | PresentParaphrase(n) => {
                let kind = if matches!(action, PresentDetection(_)) { CardKind::Direct } else { CardKind::Paraphrase };
                match self.feeds.numbered(kind, n, self.now) {
                    Some(p) => self.present(p, op, bible),
                    None => Outcome::NoOp("no such item"),
                }
            }
            PresentItem(ItemRef::Card(id)) => match self.feeds.card(id) {
                Some(c) => self.present(c.passage, op, bible),
                None => Outcome::NoOp("no such item"),
            },
            PresentItem(ItemRef::Queue(id)) => match self.queue.iter().find(|q| q.id == id) {
                Some(q) => {
                    let p = q.passage;
                    let out = self.present(p, op, bible);
                    if out == Outcome::Applied {
                        self.queue_active = Some(id);
                    }
                    out
                }
                None => Outcome::NoOp("no such row"),
            },
            QueueAddPassage(p, origin) => {
                if self.resolve(p, bible).is_none() {
                    return Outcome::Rejected(format!("{p} is not in {}", self.primary));
                }
                self.queue_add(p, origin)
            }
            DetectionsClear(which) => {
                if self.feeds.clear(which, self.now) { Outcome::Applied } else { Outcome::NoOp("lists are empty") }
            }
            DetectionsUndoClear(which) => {
                if self.feeds.undo_clear(which, self.now) { Outcome::Applied } else { Outcome::NoOp("nothing to restore") }
            }
            DetectionsDismiss(id) => {
                if self.feeds.dismiss(id, self.now) { Outcome::Applied } else { Outcome::NoOp("no such item") }
            }
            SuggestionsApply => {
                if self.feeds.apply_pending(self.now) { Outcome::Applied } else { Outcome::NoOp("no updates") }
            }
            ParaphrasesFreeze(v) => {
                if self.feeds.paraphrases_frozen == v {
                    return Outcome::NoOp("already set");
                }
                self.feeds.paraphrases_frozen = v;
                if !v {
                    self.feeds.apply_pending(self.now);
                    self.feeds.expire(self.now);
                }
                Outcome::Applied
            }
            DirectApply => {
                if self.feeds.apply_direct() { Outcome::Applied } else { Outcome::NoOp("no updates") }
            }
            DirectFreeze(v) => {
                if self.feeds.direct_frozen == v {
                    return Outcome::NoOp("already set");
                }
                self.feeds.direct_frozen = v;
                if !v {
                    self.feeds.apply_direct();
                }
                Outcome::Applied
            }
            ListenToggle => {
                if !self.listening
                    && let Some(why) = &self.listen_blocked {
                        return Outcome::Rejected(why.clone());
                    }
                self.listening = !self.listening;
                self.restart = self.listening && self.run.is_some();
                self.effects.push(Effect::Listen(self.listening));
                Outcome::Applied
            }
            ThemeSet(name) => {
                let Some(t) = self.themes.iter().find(|t| t.eq_ignore_ascii_case(name.trim())).cloned() else {
                    return Outcome::Rejected(format!("No theme called {name:?}"));
                };
                self.main_theme = Some(t.clone());
                self.effects.push(Effect::MainTheme(t));
                Outcome::Applied
            }
            DetectThreshold(v) => {
                let v = v.clamp(500, 1000);
                self.detect_threshold = v;
                self.effects.push(Effect::DetectThreshold(v));
                Outcome::Applied
            }
            ReadingStop => {
                if !self.reading {
                    return Outcome::NoOp("not following a reading");
                }
                self.reading = false;
                self.effects.push(Effect::ReadingStop);
                Outcome::Applied
            }
            SongPreview(key) => self.preview_song(key),
            SongPresent(key) => self.present_song(&key),
            SongNext | SongPrev => self.step_song(action == SongNext),
            SongJump(n) => self.jump_song(n),
            SongFollowSet(v) if v == self.songs.follow => Outcome::NoOp("already set"),
            SongFollowSet(_) | SongFollowToggle => {
                self.songs.follow = !self.songs.follow;
                Outcome::Applied
            }
            SongNextItem | SongPrevItem => self.step_song_item(action == SongNextItem),
            SessionNew => {
                if self.listening || self.run.is_some() {
                    return Outcome::Rejected("Stop listening before starting a new session".into());
                }
                if self.on_air {
                    return Outcome::Rejected("Go off air before starting a new session".into());
                }
                self.session = SessionRev(self.session.0 + 1);
                self.feeds.reset();
                self.reading = false;
                // STT-67: the service is over, so its queue, Preview and Live verse go too.
                self.queue.clear();
                self.queue_active = None;
                self.queue_start = false;
                self.preview = None;
                self.preview_rev += 1;
                if !matches!(self.live.content, LiveContent::Cleared(_)) {
                    self.commit(LiveContent::Cleared(ClearMode::Background), true);
                }
                self.explicit_clear = false;
                self.before_clear = None;
                self.songs.last = None;
                self.effects.push(Effect::SessionReset(self.session));
                Outcome::Applied
            }
        }
    }

}
