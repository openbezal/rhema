//! Cuts a sentence into the pieces the model knows (BERT's lower-case WordPiece).

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Longer words are not looked up.
const LONGEST_WORD: usize = 100;

pub struct Pieces {
    /// Every piece, one after the other: thirty thousand of them, so none has memory of its own.
    text: Box<str>,
    /// Where each begins in `text`, by its number, and where the last one ends.
    starts: Box<[u32]>,
    /// Their numbers, in the order of the pieces as words.
    sorted: Box<[u32]>,
    start: u32,
    end: u32,
    unknown: u32,
}

impl Pieces {
    /// `vocabulary`: one piece a line, in the order of their numbers.
    pub fn new(vocabulary: &str) -> Option<Self> {
        let (mut text, mut starts) = (String::with_capacity(vocabulary.len()), vec![0]);
        for piece in vocabulary.lines() {
            text.push_str(piece);
            starts.push(u32::try_from(text.len()).ok()?);
        }
        let sorted = (0..u32::try_from(starts.len() - 1).ok()?).collect();
        let mut out = Self { text: text.into(), starts: starts.into(), sorted, start: 0, end: 0, unknown: 0 };
        let mut sorted = std::mem::take(&mut out.sorted);
        sorted.sort_by_key(|n| out.piece(*n));
        out.sorted = sorted;
        (out.start, out.end, out.unknown) = (out.id("[CLS]")?, out.id("[SEP]")?, out.id("[UNK]")?);
        Some(out)
    }

    fn piece(&self, n: u32) -> &str {
        &self.text[self.starts[n as usize] as usize..self.starts[n as usize + 1] as usize]
    }

    /// The number of a piece; the last one, should it be there twice.
    fn id(&self, piece: &str) -> Option<u32> {
        let after = self.sorted.partition_point(|n| self.piece(*n) <= piece);
        self.sorted[..after].last().copied().filter(|n| self.piece(*n) == piece)
    }

    /// At most `most` numbers, with the start and end marks.
    pub fn cut(&self, text: &str, most: usize) -> Vec<u32> {
        let mut out = vec![self.start];
        for word in split(text) {
            self.word(&word, &mut out);
        }
        out.truncate(most.saturating_sub(1));
        out.push(self.end);
        out
    }

    /// The longest known piece first, then the longest that continues it.
    fn word(&self, word: &str, out: &mut Vec<u32>) {
        let from = out.len();
        let mut rest = word;
        let mut piece = String::new();
        while !rest.is_empty() && word.chars().count() <= LONGEST_WORD {
            let mut end = rest.len();
            let id = loop {
                piece.clear();
                if rest.len() < word.len() {
                    piece.push_str("##");
                }
                piece.push_str(&rest[..end]);
                if let Some(id) = self.id(&piece) {
                    break Some(id);
                }
                match rest[..end].char_indices().next_back() {
                    Some((i, _)) if i > 0 => end = i,
                    _ => break None,
                }
            };
            let Some(id) = id else { break };
            out.push(id);
            rest = &rest[end..];
        }
        if !rest.is_empty() {
            out.truncate(from);
            out.push(self.unknown);
        }
    }
}

/// Lower-case words without accents; every punctuation mark is a word of its own.
fn split(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for c in text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase) {
        if c.is_whitespace() {
            open = false;
        } else if c.is_control() || matches!(c, '\u{fffd}' | '\u{200b}'..='\u{200f}' | '\u{feff}' | '\u{ad}') {
            // Dropped without ending the word.
        } else if alone(c) {
            out.push(c.into());
            open = false;
        } else {
            match out.last_mut().filter(|_| open) {
                Some(w) => w.push(c),
                None => out.push(c.into()),
            }
            open = true;
        }
    }
    out
}

fn alone(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '¡' | '§' | '«' | '¶' | '·' | '»' | '¿' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}')
        // Chinese characters.
        || matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_cut_into_the_longest_known_pieces() {
        let p = Pieces::new("[PAD]\n[UNK]\n[CLS]\n[SEP]\nshep\n##herd\n##herds\nlord\n'\ns\n,").unwrap();
        assert_eq!(p.cut("The LÓRD’s, shepherds", 20), [2, 1, 7, 1, 9, 10, 4, 6, 3]);
        assert_eq!(p.cut("lord's", 20), [2, 7, 8, 9, 3]);
        assert_eq!(p.cut("lord lord lord", 3), [2, 7, 3]);
        assert_eq!(p.cut("", 9), [2, 3]);
        assert!(Pieces::new("a\nb").is_none());
        let twice = Pieces::new("[UNK]\n[CLS]\n[SEP]\nlord\nlord").unwrap();
        assert_eq!(twice.cut("lord", 9), [1, 4, 2]);
    }
}
