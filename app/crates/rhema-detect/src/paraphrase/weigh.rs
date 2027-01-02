//! How well what was said fits one verse (DET-64): the rare words they share, the longest run of
//! words in the same order, and how close they are in meaning. Everyday words count for little, so
//! "one, two, go" is not a verse.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Words are compared by their first letters, so "gives" and "giveth" match.
const STEM: usize = 5;
/// A word never said in ordinary preaching weighs at most its rarity in the Bible.
static EVERYDAY: LazyLock<HashMap<&'static str, f32>> = LazyLock::new(|| {
    include_str!("everyday.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (word, weight) = l.split_once(' ')?;
            Some((word, weight.parse().ok()?))
        })
        .collect()
});

/// Lowercase words, without apostrophes ("don't" is "dont").
pub fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace(['\'', '’'], "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The part of a word that is compared.
pub fn stem(word: &str) -> &str {
    word.char_indices().nth(STEM).map_or(word, |(i, _)| &word[..i])
}

/// How rare each word is in the Bible: `ln(verses / verses holding it)`.
#[derive(Clone, Debug, Default)]
pub struct Rarity(HashMap<String, f32>);

impl Rarity {
    pub fn new<T: AsRef<str>>(verses: impl IntoIterator<Item = T>) -> Self {
        let mut held: HashMap<String, u32> = HashMap::new();
        let mut total = 0u32;
        for v in verses {
            total += 1;
            let w = words(v.as_ref());
            for s in w.iter().map(|w| stem(w)).collect::<HashSet<_>>() {
                match held.get_mut(s) {
                    Some(n) => *n += 1,
                    None => {
                        held.insert(s.to_owned(), 1);
                    }
                }
            }
        }
        let all = (total + 1) as f32;
        Self(held.into_iter().map(|(s, n)| (s, (all / (n + 1) as f32).ln())).collect())
    }

    /// 0 for a word the Bible does not use.
    pub fn weight(&self, word: &str) -> f32 {
        let s = stem(word);
        let bible = self.0.get(s).copied().unwrap_or(0.0);
        EVERYDAY.get(s).map_or(bible, |e| e.min(bible))
    }
}

/// What was said, with each word's weight.
pub struct Said {
    words: Vec<String>,
    weights: Vec<f32>,
}

/// How what was said fits one wording of a verse.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    /// Weight of the different words shared, wherever they stand.
    pub shared: f32,
    /// How many there are, leaving out the most common ones.
    pub terms: u16,
    /// Weight and length of the heaviest run of words in the same order.
    pub run: f32,
    pub run_words: u16,
    /// The whole verse was said.
    pub whole: bool,
}

/// Below this a shared word ("the", "you") is not worth mentioning.
const TELLING: f32 = 3.0;

impl Said {
    /// Keeps the last `longest` words.
    pub fn new(text: &str, longest: usize, rarity: &Rarity) -> Self {
        let mut words = words(text);
        if words.len() > longest {
            words.drain(..words.len() - longest);
        }
        let weights = words.iter().map(|w| rarity.weight(w)).collect();
        Self { words, weights }
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn fit(&self, verse: &[String]) -> Fit {
        let mut fit = Fit::default();
        // `row[j]`: length and weight of the run ending at this word and `verse[j - 1]`.
        let mut row = vec![(0u16, 0f32); verse.len() + 1];
        for (w, &weight) in self.words.iter().zip(&self.weights) {
            for j in (0..verse.len()).rev() {
                row[j + 1] = if *w == verse[j] { (row[j].0 + 1, row[j].1 + weight) } else { (0, 0.0) };
                let (n, sum) = row[j + 1];
                if sum > fit.run || (sum == fit.run && n > fit.run_words) {
                    (fit.run_words, fit.run) = (n, sum);
                }
                fit.whole |= usize::from(n) == verse.len();
            }
        }
        let stems: HashSet<&str> = verse.iter().map(|w| stem(w)).collect();
        let mut seen = HashSet::new();
        for (w, &weight) in self.words.iter().zip(&self.weights) {
            let s = stem(w);
            if stems.contains(s) && seen.insert(s) {
                fit.shared += weight;
                fit.terms += u16::from(weight >= TELLING);
            }
        }
        fit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rarity() -> Rarity {
        let filler = (0..5000).map(|i| format!("the word{i} and"));
        Rarity::new(filler.chain(["Jesus wept.".into(), "the LORD is my shepherd; I shall not want.".into()]))
    }

    #[test]
    fn everyday_words_weigh_little_and_unknown_ones_nothing() {
        let r = rarity();
        assert!(r.weight("the") < 1.0);
        assert!(r.weight("shepherd") > 7.0);
        assert_eq!(r.weight("microphone"), 0.0);
        // Rare in this Bible, said all the time by preachers.
        assert!(r.weight("jesus") < 4.0);
    }

    #[test]
    fn a_run_is_the_heaviest_one_and_repeats_count_once() {
        let r = rarity();
        let verse = words("the LORD is my shepherd; I shall not want.");
        let fit = Said::new("shepherd shepherd the lord is my shepherd okay", 64, &r).fit(&verse);
        assert_eq!(fit.run_words, 5);
        assert!(!fit.whole);
        let once = Said::new("the lord is my shepherd", 64, &r).fit(&verse);
        assert_eq!(fit.shared, once.shared);
        assert!(Said::new("he says the lord is my shepherd I shall not want amen", 64, &r).fit(&verse).whole);
    }

    #[test]
    fn stems_are_cut_on_letters_not_bytes() {
        assert_eq!(stem("Ọlọ́run"), "Ọlọ́r");
        assert_eq!(stem("sin"), "sin");
        assert_eq!(words("Don’t stop"), ["dont", "stop"]);
    }
}
