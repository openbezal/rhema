//! Whether a word that was heard could be a word of the song.
//!
//! Speech-to-text writes sung words down by ear: "night" for "light", "savour" for "saviour". So
//! words are compared by their letters and by a rough outline of how they sound, in which vowels
//! count for little and consonants made in the same place of the mouth are one.

/// Alike enough to be the same word.
pub(super) const ALIKE: f32 = 0.6;

/// The consonants of a folded word, those that are easily confused written as one letter.
pub(super) fn outline(word: &str) -> String {
    let c: Vec<char> = word.chars().collect();
    let mut out = String::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied();
        let mut wide = 1;
        let sound = match c[i] {
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' => (i == 0).then_some('a'),
            'k' if i == 0 && next == Some('n') => None,
            'w' if i == 0 && next == Some('r') => None,
            // "Hallelujah" and "alleluia".
            'h' => (i == 0).then_some('a'),
            'w' => (i == 0).then_some('w'),
            'g' if i > 0 && next == Some('h') => {
                wide = 2;
                None
            }
            'p' if next == Some('h') => {
                wide = 2;
                Some('f')
            }
            't' if next == Some('h') => {
                wide = 2;
                Some('t')
            }
            'c' | 's' if next == Some('h') => {
                wide = 2;
                Some('s')
            }
            'c' if matches!(next, Some('e' | 'i' | 'y')) => Some('s'),
            's' | 'z' | 'j' | 'x' => Some('s'),
            'c' | 'k' | 'g' | 'q' => Some('k'),
            'b' | 'p' => Some('p'),
            'd' | 't' => Some('t'),
            'f' | 'v' => Some('f'),
            other => Some(other),
        };
        if let Some(s) = sound
            && !out.ends_with(s)
        {
            out.push(s);
        }
        i += wide;
    }
    out
}

/// 1 when equal, 0 when nothing is shared.
fn closeness(a: &[char], b: &[char]) -> f32 {
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(corner + 1);
        }
    }
    1.0 - row[b.len()] as f32 / longest as f32
}

/// A folded word and its outline.
#[derive(Clone, Debug)]
pub(super) struct Heard {
    letters: Vec<char>,
    outline: Vec<char>,
}

impl Heard {
    pub fn new(folded: &str) -> Self {
        Self { letters: folded.chars().collect(), outline: outline(folded).chars().collect() }
    }

    /// How alike two words are, 0–1.
    pub fn like(&self, other: &Heard) -> f32 {
        if self.letters == other.letters {
            return 1.0;
        }
        let letters = closeness(&self.letters, &other.letters);
        let sound = closeness(&self.outline, &other.outline);
        // Short words share an outline too easily for it to say much.
        if self.letters.len().min(other.letters.len()) <= 3 {
            return 0.75 * letters + 0.25 * sound;
        }
        let both = 0.5 * letters + 0.5 * sound;
        if self.outline == other.outline && self.outline.len() >= 2 { both.max(0.8) } else { both }
    }

    /// The last word of unfinished text may be cut short: "mer" on the way to "mercy".
    pub fn begins(&self, whole: &Heard) -> bool {
        self.letters.len() >= 3 && whole.letters.starts_with(&self.letters)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alike(a: &str, b: &str) -> bool {
        Heard::new(a).like(&Heard::new(b)) >= ALIKE
    }

    #[test]
    fn words_that_sound_alike_are_alike() {
        for (a, b) in [("mercy", "mercy"), ("light", "night"), ("savior", "saviour"), ("hallelujah", "alleluia"), ("grace", "grays"), ("morning", "mourning"), ("knight", "night"), ("father", "farther"), ("glory", "glories")] {
            assert!(alike(a, b), "{a} / {b}");
        }
    }

    #[test]
    fn other_words_are_not() {
        for (a, b) in [("mercy", "river"), ("the", "to"), ("you", "me"), ("king", "all"), ("stone", "morning"), ("to", "die"), ("we", "he"), ("water", "daughter's"), ("children", "mountain")] {
            assert!(!alike(a, b), "{a} / {b}");
        }
        assert!(Heard::new("mer").begins(&Heard::new("mercy")) && !Heard::new("me").begins(&Heard::new("mercy")));
    }
}
