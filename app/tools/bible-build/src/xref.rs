//! openbible.info `cross_references.txt` (DATA-11): `From Verse\tTo Verse\tVotes`, OSIS refs such
//! as `Gen.1.1` and ranges such as `John.1.1-John.1.3` or `Matt.5.1-Matt.7.29`.

use rhema_bible::schema::book_by_osis;
use rhema_core::canon;

use crate::BuildError;
use crate::validate::MAX_VERSE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XrefRow {
    pub from: (u8, u16, u16),
    pub to_book: u8,
    pub to_start: (u16, u16),
    pub to_end: (u16, u16),
    pub votes: i64,
}

fn verse_ref(s: &str) -> Result<(u8, u16, u16), String> {
    let mut parts = s.split('.');
    let (Some(b), Some(c), Some(v), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(format!("{s:?} is not Book.Chapter.Verse"));
    };
    let book = book_by_osis(b).ok_or_else(|| format!("unknown book {b:?}"))?;
    let info = canon::book(book).ok_or_else(|| format!("unknown book {b:?}"))?;
    let chapter: u16 = c.parse().map_err(|_| format!("bad chapter in {s:?}"))?;
    let verse: u16 = v.parse().map_err(|_| format!("bad verse in {s:?}"))?;
    if chapter < 1 || chapter > info.chapters {
        return Err(format!("{s:?}: {} has {} chapters", info.english, info.chapters));
    }
    if verse < 1 || i64::from(verse) > MAX_VERSE {
        return Err(format!("{s:?}: verse out of range"));
    }
    Ok((book, chapter, verse))
}

/// Last `(chapter, verse)` of a book, from the versification of the translations being built.
pub type EndOfBook<'a> = &'a dyn Fn(u8) -> Option<(u16, u16)>;

fn line(text: &str, end_of_book: EndOfBook<'_>, out: &mut Vec<XrefRow>) -> Result<(), String> {
    let mut f = text.split('\t');
    let (Some(from), Some(to), Some(votes)) = (f.next(), f.next(), f.next()) else {
        return Err("expected three tab-separated fields".into());
    };
    let from = verse_ref(from)?;
    let (start, end) = match to.split_once('-') {
        Some((a, b)) => (verse_ref(a)?, verse_ref(b)?),
        None => {
            let a = verse_ref(to)?;
            (a, a)
        }
    };
    if end < start {
        return Err(format!("range {to:?} ends before it starts"));
    }
    let votes: i64 = votes.trim().parse().map_err(|_| format!("bad votes {votes:?}"))?;
    if start.0 == end.0 {
        out.push(XrefRow { from, to_book: start.0, to_start: (start.1, start.2), to_end: (end.1, end.2), votes });
        return Ok(());
    }
    // A range across books (`2Chr.36.22-Ezra.1.3`, 18 rows upstream) cannot be one row of the
    // §4.3 schema, which has a single `to_book`. It is kept as one row per book with the same
    // votes: start → end of its book, whole books between, start of the last book → end.
    for book in start.0..=end.0 {
        let first = if book == start.0 { (start.1, start.2) } else { (1, 1) };
        let last = if book == end.0 {
            (end.1, end.2)
        } else {
            end_of_book(book).ok_or_else(|| format!("range {to:?}: no versification for book {book}"))?
        };
        out.push(XrefRow { from, to_book: book, to_start: first, to_end: last, votes });
    }
    Ok(())
}

/// Parses the whole file. A range across books becomes one row per book. A BOM and CRLF are accepted; the `From Verse` header line is skipped;
/// any other unparseable line fails with its 1-based line number.
pub fn parse(text: &str, end_of_book: EndOfBook<'_>) -> Result<Vec<XrefRow>, BuildError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let l = raw.strip_suffix('\r').unwrap_or(raw);
        if l.is_empty() || (i == 0 && l.starts_with("From Verse")) {
            continue;
        }
        line(l, end_of_book, &mut out).map_err(|msg| BuildError::CrossReference { line: i + 1, msg })?;
    }
    if out.is_empty() {
        return Err(BuildError::CrossReference { line: 0, msg: "file holds no cross-references".into() });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eob(b: u8) -> Option<(u16, u16)> {
        let ch = canon::book(b)?.chapters;
        Some((ch, 30))
    }
    fn parse(t: &str) -> Result<Vec<XrefRow>, BuildError> {
        super::parse(t, &eob)
    }

    #[test]
    fn ranges_across_books_split_per_book() {
        let rows = parse("Ezra.1.1\t2Chr.36.22-Ezra.1.3\t7\n").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].to_book, rows[0].to_start, rows[0].to_end, rows[0].votes), (14, (36, 22), (36, 30), 7));
        assert_eq!((rows[1].to_book, rows[1].to_start, rows[1].to_end, rows[1].votes), (15, (1, 1), (1, 3), 7));
        let rows = parse("Gen.1.1\t2John.1.1-Jude.1.2\t1\n").unwrap();
        assert_eq!(rows.iter().map(|r| r.to_book).collect::<Vec<_>>(), [63, 64, 65]);
        assert_eq!((rows[1].to_start, rows[1].to_end), ((1, 1), (1, 30)));
    }

    #[test]
    fn parses_ranges_and_header() {
        let rows = parse("\u{feff}From Verse\tTo Verse\tVotes\t#www.openbible.info CC-BY\r\nGen.1.1\tJohn.1.1-John.1.3\t361\r\nGen.1.1\tPs.96.5\t59\nGen.1.2\tMatt.5.1-Matt.7.29\t-2\n").unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], XrefRow { from: (1, 1, 1), to_book: 43, to_start: (1, 1), to_end: (1, 3), votes: 361 });
        assert_eq!((rows[1].to_start, rows[1].to_end), ((96, 5), (96, 5)));
        assert_eq!((rows[2].to_start, rows[2].to_end, rows[2].votes), ((5, 1), (7, 29), -2));
    }

    #[test]
    fn bad_lines_fail_with_their_number() {
        let err = |t: &str| match parse(t) {
            Err(BuildError::CrossReference { line, .. }) => line,
            other => panic!("{other:?}"),
        };
        assert_eq!(err("From Verse\tTo Verse\tVotes\nGen.1.1\tJohn.1.1\t3\nFoo.1.1\tGen.1.1\t1\n"), 3);
        assert_eq!(err("Gen.1.1\tJohn.22.1\t3\n"), 1);
        assert_eq!(err("Gen.1.1\tJohn.1.3-John.1.1\t3\n"), 1);
        assert_eq!(err("Gen.1.1\tActs.1.1-John.1.1\t3\n"), 1);
        assert_eq!(err("Gen.1.1\tJohn.1.1\tmany\n"), 1);
        assert_eq!(err("Gen.1.1 John.1.1 3\n"), 1);
        assert_eq!(err(""), 0);
    }
}
