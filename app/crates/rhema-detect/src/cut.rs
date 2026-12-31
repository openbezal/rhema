//! A reference the recogniser cut in two (DET-43b): "look at Hebrews" / "chapter 11 verse 4", or
//! "2nd Samuel chapter 20" / "4, …" for chapter 24. What was left hanging at the end of one
//! utterance is put in front of the next, which then reads as if it had been heard whole.

use crate::books;
use crate::parse::Exists;
use crate::text::Tok;

/// The end of `toks` that may go on in the next utterance: a book's name, or "[book] chapter 20"
/// with a round number. Nothing after a full stop or a comma.
pub fn hanging(toks: &[Tok]) -> Option<Vec<Tok>> {
    let n = toks.len();
    let spans = books::find_exact(toks);
    let book_ending_at = |end: usize| spans.iter().find(|s| s.end == end).map(|s| s.start);
    if let Some(start) = book_ending_at(n) {
        return Some(toks[start..].to_vec());
    }
    let chapter = n.checked_sub(2)?;
    let round = matches!(toks[n - 1], Tok::Num { v: 20..=90, ext: true, .. });
    if !(round && toks[chapter].is_word("chapter")) {
        return None;
    }
    Some(toks[book_ending_at(chapter).unwrap_or(chapter)..].to_vec())
}

/// `toks` with what was left hanging before it, when it goes on from there: "chapter N" after a
/// book's name, or a digit on its own after a round chapter, if there is such a chapter.
pub fn join(hanging: &[Tok], toks: &[Tok], ex: &dyn Exists) -> Option<Vec<Tok>> {
    if let Some(Tok::Num { v: tens, spoken, .. }) = hanging.last() {
        let Some(Tok::Num { v: digit @ 1..=9, .. }) = toks.first() else { return None };
        if !matches!(toks.get(1), None | Some(Tok::Stop | Tok::Comma)) {
            return None;
        }
        let v = tens + digit;
        let book = books::find_exact(hanging).last().map(|s| s.book);
        if !book.is_none_or(|b| ex.chapter(b, v as u16)) {
            return None;
        }
        let mut whole = hanging[..hanging.len() - 1].to_vec();
        whole.push(Tok::Num { v, spoken: *spoken, ext: false, single: false });
        whole.extend_from_slice(&toks[1..]);
        return Some(whole);
    }
    let goes_on = toks.first().is_some_and(|t| t.is_word("chapter")) && matches!(toks.get(1), Some(Tok::Num { .. }));
    goes_on.then(|| [hanging, toks].concat())
}
