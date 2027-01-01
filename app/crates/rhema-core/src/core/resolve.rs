//! Verified verse text and stepping through the primary translation (DATA-17).

use super::*;
use crate::canon;

impl Core {
    /// Verified text for every verse in the primary; secondary is optional per verse and never
    /// blocks a valid primary (DATA-17).
    pub(super) fn resolve(&self, p: Passage, bible: &dyn VerseLookup) -> Option<LiveContent> {
        let texts = verified_texts(bible, &self.primary, &p)?;
        let verses = texts
            .into_iter()
            .map(|(v, primary)| {
                let secondary = self.secondary.as_ref().and_then(|c| bible.text(c, v)).filter(|t| !t.is_empty());
                LiveVerse { verse: v, primary, secondary }
            })
            .collect();
        Some(LiveContent::Scripture { passage: p, book: self.book_names.get(&p.book).cloned(), primary: self.primary.clone(), secondary: self.secondary.clone(), verses })
    }

    /// The verse after `r`, crossing chapters, stopping at the end of the book.
    /// Skips verses the primary omits; a chapter ends at its last verse in the primary.
    pub(super) fn step_after(&self, r: PassageRef, bible: &dyn VerseLookup) -> Option<PassageRef> {
        let has = |v: PassageRef| bible.text(&self.primary, v).is_some_and(|t| !t.is_empty());
        let max = bible.max_verse(r.book, r.chapter).unwrap_or(0);
        if let Some(v) = (r.verse.saturating_add(1)..=max).filter_map(|v| PassageRef::new(r.book, r.chapter, v)).find(|&v| has(v)) {
            return Some(v);
        }
        let chapters = canon::book(r.book)?.chapters;
        let ch = r.chapter.checked_add(1).filter(|&c| c <= chapters)?;
        let max = bible.max_verse(r.book, ch)?;
        (1..=max).filter_map(|v| PassageRef::new(r.book, ch, v)).find(|&v| has(v))
    }

    /// The verse before `r`, crossing chapters, stopping at the start of the book.
    pub(super) fn step_before(&self, r: PassageRef, bible: &dyn VerseLookup) -> Option<PassageRef> {
        let has = |v: PassageRef| bible.text(&self.primary, v).is_some_and(|t| !t.is_empty());
        if let Some(v) = (1..r.verse).rev().filter_map(|v| PassageRef::new(r.book, r.chapter, v)).find(|&v| has(v)) {
            return Some(v);
        }
        let ch = r.chapter.checked_sub(1).filter(|&c| c >= 1)?;
        let max = bible.max_verse(r.book, ch)?;
        (1..=max).rev().filter_map(|v| PassageRef::new(r.book, ch, v)).find(|&v| has(v))
    }

}

/// Verified primary text for a passage (DATA-17). A single verse must exist. A range must have
/// its first and last verse; verses the translation omits inside it (empty placeholders such as
/// ESV Matthew 17:21) are skipped. A malformed passage resolves to nothing.
pub fn verified_texts(bible: &dyn VerseLookup, code: &TranslationCode, p: &Passage) -> Option<Vec<(PassageRef, Arc<str>)>> {
    if p.start == 0 || p.end < p.start || PassageRef::new(p.book, p.chapter, p.end).is_none() {
        return None;
    }
    let text = |v: PassageRef| bible.text(code, v).filter(|t| !t.is_empty());
    text(p.first())?;
    text(p.last())?;
    let out: Vec<_> = p.verses().filter_map(|v| text(v).map(|t| (v, t))).collect();
    (!out.is_empty()).then_some(out)
}
