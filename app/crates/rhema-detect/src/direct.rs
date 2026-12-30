//! Direct-reference context and resolution (DET-30, DET-40 – DET-47, DET-71). Only a validated
//! address with an explicit chapter can establish context; bare or fuzzy names are Candidates that
//! never replace it and never resolve a book-less "verse N" (fixes #175).

use std::collections::VecDeque;

use rhema_core::canon;
use rhema_core::{Passage, PassageRef};

use crate::clock::Millis;
use crate::parse::{Analysis, Exists, Form, Item, MentionKind};

/// Context windows (§3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Windows {
    /// Established context resolves book-less continuations (DET-42).
    pub context_ms: Millis,
    /// Bare colon / pair corrections (DET-31, DET-42).
    pub correction_ms: Millis,
    /// Parked reference and Candidate completion (DET-43).
    pub park_ms: Millis,
}

impl Default for Windows {
    fn default() -> Self {
        Self {
            context_ms: 90_000,
            correction_ms: 30_000,
            park_ms: 15_000,
        }
    }
}

/// `Established{book, chapter?, at}`: set only by a validated address with an explicit chapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Established {
    pub book: u8,
    pub chapter: Option<u16>,
    pub at: Millis,
}

/// `Candidate{book, at}`: a bare book name, or a book with "verse V" and no chapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub book: u8,
    pub at: Millis,
}

/// `Parked{book, chapter, at}`: a valid chapter with no verse. Never emitted on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parked {
    pub book: u8,
    pub chapter: u16,
    pub at: Millis,
}

/// Recent history size (DET-47).
pub const HISTORY: usize = 5;

/// All direct-detection state. Cloned for speculative partials; mutated only by finals.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub established: Option<Established>,
    pub candidate: Option<Candidate>,
    pub parked: Option<Parked>,
    pub history: VecDeque<Passage>,
}

/// How a direct hit was resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Book, chapter and verse were all spoken.
    Explicit,
    /// Fuzzy book name with a full address.
    Fuzzy,
    /// Book-less continuation in Established context.
    Contextual,
    /// Completion of a Parked reference or Candidate.
    Parked,
    /// Bare pair/colon correction.
    Correction,
    /// "previous verse" re-emit.
    Previous,
}

/// A validated direct reference, before text lookup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub passage: Passage,
    pub confidence: f32,
    pub origin: Origin,
    /// Token position in the utterance (recency for the Auto target, DET-74).
    pub pos: usize,
    /// Last number may still grow; hold on a partial (DET-111).
    pub held: bool,
}

/// A mention after correction merging.
#[derive(Clone, Copy, Debug)]
struct Ref {
    pos: usize,
    book: Option<(u8, bool)>,
    bare_name: bool,
    bare_num: Option<u16>,
    form: Form,
    chapter: Option<u16>,
    verse: Option<u16>,
    end: Option<u16>,
    chapter_kw: bool,
    held: bool,
}

fn to_refs(an: &Analysis) -> Vec<Ref> {
    let mut out: Vec<Ref> = Vec::new();
    let mut correcting = false;
    for it in &an.items {
        let (pos, kind) = match it {
            Item::Correct { .. } => {
                correcting = true;
                continue;
            }
            Item::Mention { pos, kind } => (*pos, kind),
        };
        let r = match kind {
            MentionKind::Book {
                book,
                fuzzy,
                addr: None,
            } => Ref {
                pos,
                book: Some((*book, *fuzzy)),
                bare_name: true,
                bare_num: None,
                form: Form::ChapterOnly,
                chapter: None,
                verse: None,
                end: None,
                chapter_kw: false,
                held: false,
            },
            MentionKind::Book {
                book,
                fuzzy,
                addr: Some(a),
            } => Ref {
                pos,
                book: Some((*book, *fuzzy)),
                bare_name: false,
                bare_num: None,
                form: a.form,
                chapter: a.chapter,
                verse: a.verse,
                end: a.end,
                chapter_kw: a.chapter_kw,
                held: a.held,
            },
            MentionKind::Bookless(a) => Ref {
                pos,
                book: None,
                bare_name: false,
                bare_num: None,
                form: a.form,
                chapter: a.chapter,
                verse: a.verse,
                end: a.end,
                chapter_kw: a.chapter_kw,
                held: a.held,
            },
            MentionKind::BareNum { n, held } => Ref {
                pos,
                book: None,
                bare_name: false,
                bare_num: Some(*n),
                form: Form::ChapterOnly,
                chapter: None,
                verse: None,
                end: None,
                chapter_kw: false,
                held: *held,
            },
        };
        let mergeable = out.last().is_some_and(|l| !l.bare_name);
        if correcting && mergeable && !r.bare_name {
            let last = out.last_mut().expect("checked");
            merge(last, r);
        } else {
            out.push(r);
        }
        correcting = false;
    }
    out
}

/// DET-30: the address after a correction overrides the one before; unmodified parts carry over;
/// a missing verse stays missing.
fn merge(last: &mut Ref, m: Ref) {
    if m.book.is_some() {
        *last = m;
        return;
    }
    last.held = m.held;
    last.pos = m.pos;
    if let Some(n) = m.bare_num {
        if last.chapter.is_some() {
            last.verse = Some(n);
        } else {
            last.chapter = Some(n);
        }
        last.end = None;
        return;
    }
    if m.chapter.is_some() {
        last.chapter = m.chapter;
        last.verse = m.verse;
        last.end = m.end;
        last.chapter_kw |= m.chapter_kw;
        if last.book.is_some() && m.verse.is_some() {
            last.form = if m.form == Form::Pair {
                Form::Pair
            } else {
                Form::Colon
            };
        } else {
            last.form = m.form;
        }
    } else if m.verse.is_some() {
        last.verse = m.verse;
        last.end = m.end;
        if last.chapter.is_some() && last.book.is_some() {
            last.form = Form::Colon;
        }
    }
}

/// Resolution outcome for one utterance.
#[derive(Debug, Default)]
pub struct Resolved {
    pub hits: Vec<Hit>,
    /// Books named in the utterance (exact spans).
    pub books: Vec<u8>,
}

struct Run<'a> {
    ctx: &'a mut Context,
    now: Millis,
    w: Windows,
    ex: &'a dyn Exists,
    touched_park: bool,
    touched_cand: bool,
    hits: Vec<Hit>,
    pair: Option<(Hit, u8, u16)>,
}

impl Run<'_> {
    fn fresh(&self, at: Millis, window: Millis) -> bool {
        self.now.saturating_sub(at) <= window
    }
    fn est_fresh(&self) -> Option<Established> {
        self.ctx
            .established
            .filter(|e| self.fresh(e.at, self.w.context_ms))
    }
    fn est_correctable(&self) -> Option<Established> {
        self.ctx
            .established
            .filter(|e| self.fresh(e.at, self.w.correction_ms))
    }
    fn park_fresh(&self) -> Option<Parked> {
        self.ctx.parked.filter(|p| self.fresh(p.at, self.w.park_ms))
    }
    fn cand_fresh(&self) -> Option<Candidate> {
        self.ctx
            .candidate
            .filter(|c| self.fresh(c.at, self.w.park_ms))
    }
    fn context_conf(&self, at: Millis) -> f32 {
        if self.fresh(at, self.w.correction_ms) {
            0.92
        } else {
            0.84
        }
    }

    fn establish(&mut self, book: u8, chapter: Option<u16>) {
        self.ctx.established = Some(Established {
            book,
            chapter,
            at: self.now,
        });
    }

    /// Record a rejected address as correction context (DET-45/46). A book-less address resolved
    /// from Established context keeps that context's age: a reference that does not exist is not
    /// a confirmed address and must not restart the 90 s window (DET-42).
    fn reject(&mut self, book: u8, chapter: Option<u16>, origin: Origin) {
        let kept = self
            .ctx
            .established
            .filter(|e| e.book == book && matches!(origin, Origin::Contextual | Origin::Correction))
            .map(|e| e.at);
        self.ctx.established = Some(Established {
            book,
            chapter,
            at: kept.unwrap_or(self.now),
        });
    }

    /// Validate and build a hit. `None` (with context updated per DET-45/46) when it does not exist.
    fn validate(
        &mut self,
        book: u8,
        chapter: u16,
        verse: u16,
        end: Option<u16>,
        origin: Origin,
    ) -> Option<Passage> {
        if !self.ex.chapter(book, chapter) {
            self.reject(book, None, origin);
            return None;
        }
        if !self.ex.verse(book, chapter, verse) {
            self.reject(book, Some(chapter), origin);
            return None;
        }
        let r = PassageRef {
            book,
            chapter,
            verse,
        };
        // DET-51: a range end beyond the chapter or before the start is dropped; the start stays.
        let p = match end {
            Some(e) if e > verse && self.ex.verse(book, chapter, e) => {
                Passage::range(r, e).unwrap_or(Passage::verse(r))
            }
            _ => Passage::verse(r),
        };
        Some(p)
    }

    fn emit(
        &mut self,
        book: u8,
        chapter: u16,
        verse: u16,
        r: &Ref,
        confidence: f32,
        origin: Origin,
    ) -> bool {
        match self.validate(book, chapter, verse, r.end, origin) {
            Some(passage) => {
                self.hits.push(Hit {
                    passage,
                    confidence,
                    origin,
                    pos: r.pos,
                    held: r.held,
                });
                self.establish(book, Some(chapter));
                self.ctx.parked = None;
                self.ctx.candidate = None;
                true
            }
            None => false,
        }
    }

    fn book_ref(&mut self, r: &Ref, book: u8, fuzzy: bool) {
        if r.bare_name {
            if !fuzzy {
                self.ctx.candidate = Some(Candidate { book, at: self.now });
                self.touched_cand = true;
            }
            return;
        }
        // DET-44: a book with its own address discards any Parked reference.
        self.ctx.parked = None;
        self.ctx.candidate = None;
        let single = canon::book(book).is_some_and(|b| b.chapters == 1);
        let (chapter, verse) = match (r.chapter, r.verse) {
            (Some(c), None) if single && c != 1 => (Some(1), Some(c)),
            (None, Some(v)) if single => (Some(1), Some(v)),
            other => other,
        };
        let Some(chapter) = chapter else {
            // DET-27: "<book> verse V" parks the book as a Candidate; never chapter 1.
            self.ctx.candidate = Some(Candidate { book, at: self.now });
            self.touched_cand = true;
            return;
        };
        if !self.ex.chapter(book, chapter) {
            self.establish(book, None); // DET-45
            return;
        }
        let Some(verse) = verse else {
            self.ctx.parked = Some(Parked {
                book,
                chapter,
                at: self.now,
            });
            self.touched_park = true;
            if r.chapter_kw {
                self.establish(book, Some(chapter));
            }
            return;
        };
        let confidence = if fuzzy {
            0.88
        } else if matches!(r.form, Form::Colon | Form::ChapterKw | Form::NumVerse) || r.chapter_kw {
            0.99
        } else {
            0.97
        };
        self.emit(
            book,
            chapter,
            verse,
            r,
            confidence,
            if fuzzy {
                Origin::Fuzzy
            } else {
                Origin::Explicit
            },
        );
    }

    fn bare_num(&mut self, r: &Ref, n: u16) {
        if let Some(p) = self.park_fresh() {
            self.touched_park = true;
            self.emit(p.book, p.chapter, n, r, 0.92, Origin::Parked);
        } else if let Some(c) = self.cand_fresh() {
            // DET-41: a bare name never replaces Established context. "Obadiah was the governor"
            // then "6." under 1 Kings 18 resolves nothing (#175), like "chapter C" below.
            if self.est_fresh().is_some_and(|e| e.book != c.book) {
                return;
            }
            self.touched_cand = true;
            if canon::book(c.book).is_some_and(|b| b.chapters == 1) {
                self.emit(c.book, 1, n, r, 0.90, Origin::Parked);
            } else if self.ex.chapter(c.book, n) {
                self.ctx.parked = Some(Parked {
                    book: c.book,
                    chapter: n,
                    at: self.now,
                });
                self.ctx.candidate = None;
                self.touched_park = true;
            }
        }
    }

    fn verse_only(&mut self, r: &Ref, v: u16) {
        if let Some(p) = self.park_fresh() {
            self.touched_park = true;
            self.emit(p.book, p.chapter, v, r, 0.92, Origin::Parked);
        } else if let Some(e) = self.est_fresh()
            && let Some(ch) = e.chapter
        {
            let conf = self.context_conf(e.at);
            self.emit(e.book, ch, v, r, conf, Origin::Contextual);
        }
    }

    /// A book-less address carrying a chapter.
    fn chaptered(&mut self, r: &Ref, chapter: u16) {
        let correction_syntax = matches!(r.form, Form::Colon | Form::Pair | Form::NumVerse);
        let target: Option<(u8, f32, Origin)> = if correction_syntax {
            if let Some(p) = self
                .park_fresh()
                .filter(|_| r.form == Form::Colon && r.pos < 6)
            {
                self.touched_park = true;
                Some((p.book, 0.92, Origin::Parked))
            } else if let Some(e) = self.est_correctable() {
                Some((e.book, 0.90, Origin::Correction))
            } else if let Some(c) = self.cand_fresh().filter(|_| self.est_fresh().is_none()) {
                self.touched_cand = true;
                Some((c.book, 0.90, Origin::Parked))
            } else {
                None
            }
        } else {
            // "chapter C [verse V]"
            let est = self.est_fresh();
            match (self.cand_fresh(), est) {
                // A Candidate never replaces Established context; ambiguous → nothing (RC-65).
                (Some(c), Some(e)) if c.book != e.book => None,
                (Some(c), None) => {
                    self.touched_cand = true;
                    Some((c.book, 0.90, Origin::Parked))
                }
                (_, Some(e)) => Some((e.book, self.context_conf(e.at), Origin::Contextual)),
                (None, None) => self.park_fresh().map(|p| {
                    self.touched_park = true;
                    (p.book, 0.92, Origin::Parked)
                }),
            }
        };
        let Some((book, conf, origin)) = target else {
            return;
        };
        match r.verse {
            None => {
                if !self.ex.chapter(book, chapter) {
                    self.reject(book, None, origin);
                    return;
                }
                self.ctx.parked = Some(Parked {
                    book,
                    chapter,
                    at: self.now,
                });
                self.touched_park = true;
                self.establish(book, Some(chapter));
            }
            Some(v) if correction_syntax && origin == Origin::Correction => {
                // DET-31: the last valid pair in the utterance wins.
                if let Some(p) = self.check(book, chapter, v, r.end) {
                    self.pair = Some((
                        Hit {
                            passage: p,
                            confidence: conf,
                            origin,
                            pos: r.pos,
                            held: r.held,
                        },
                        book,
                        chapter,
                    ));
                }
            }
            Some(v) => {
                self.emit(book, chapter, v, r, conf, origin);
            }
        }
    }

    /// Existence check without touching context.
    fn check(&self, book: u8, chapter: u16, verse: u16, end: Option<u16>) -> Option<Passage> {
        if !self.ex.chapter(book, chapter) || !self.ex.verse(book, chapter, verse) {
            return None;
        }
        let r = PassageRef {
            book,
            chapter,
            verse,
        };
        Some(match end {
            Some(e) if e > verse && self.ex.verse(book, chapter, e) => {
                Passage::range(r, e).unwrap_or(Passage::verse(r))
            }
            _ => Passage::verse(r),
        })
    }
}

/// Resolve one utterance against `ctx`. `is_final` decides whether an untouched Parked reference
/// or Candidate is cleared (an unrelated final abandons them, RC-24).
pub fn resolve(
    ctx: &mut Context,
    an: &Analysis,
    now: Millis,
    w: Windows,
    ex: &dyn Exists,
    is_final: bool,
) -> Resolved {
    let refs = to_refs(an);
    let mut run = Run {
        ctx,
        now,
        w,
        ex,
        touched_park: false,
        touched_cand: false,
        hits: Vec::new(),
        pair: None,
    };
    for r in &refs {
        if let Some((book, fuzzy)) = r.book {
            run.book_ref(r, book, fuzzy);
        } else if let Some(n) = r.bare_num {
            run.bare_num(r, n);
        } else if let Some(c) = r.chapter {
            run.chaptered(r, c);
        } else if let Some(v) = r.verse {
            run.verse_only(r, v);
        }
    }
    if let Some((hit, book, chapter)) = run.pair.take() {
        run.hits.push(hit);
        run.establish(book, Some(chapter));
        run.ctx.parked = None;
    }
    if is_final {
        if !run.touched_park {
            run.ctx.parked = None;
        }
        if !run.touched_cand {
            run.ctx.candidate = None;
        }
    }
    // DET-29: one VerseKey per utterance.
    let mut hits: Vec<Hit> = Vec::new();
    for h in run.hits {
        if let Some(prev) = hits.iter_mut().find(|p| p.passage == h.passage) {
            if h.confidence > prev.confidence {
                *prev = h;
            }
        } else {
            hits.push(h);
        }
    }
    if is_final {
        for h in &hits {
            ctx.history.retain(|p| *p != h.passage);
            ctx.history.push_front(h.passage);
            ctx.history.truncate(HISTORY);
        }
    }
    Resolved {
        hits,
        books: an
            .books
            .iter()
            .filter(|b| !b.fuzzy)
            .map(|b| b.book)
            .collect(),
    }
}
