//! SONG-52: 50 ms per keystroke with 5,000 songs. The limit is checked in release builds:
//! `cargo test --release -p rhema-songs --test search_speed -- --nocapture`

use std::time::{Duration, Instant};

use rhema_songs::model::{HymnNumber, Song};
use rhema_songs::parse::{ParseOptions, parse};
use rhema_songs::search::{Query, SearchIndex};

/// Made-up words, a few common and most rare, as in real text. Some carry diacritics.
fn vocabulary() -> Vec<String> {
    let heads = ["ba", "lo", "mi", "ọ̀", "ka", "tẹ", "ru", "sha", "ne", "vo"];
    let tails = [
        "ran", "li", "ṣu", "mo", "den", "ta", "ké", "ril", "wa", "gbo",
    ];
    let mut out: Vec<String> = ["the", "of", "and", "light", "ọlọ́run"]
        .map(String::from)
        .into();
    for a in heads {
        for b in tails {
            out.push(format!("{a}{b}"));
            out.extend(heads.map(|c| format!("{a}{b}{c}")));
        }
    }
    out
}

struct Random(u64);

impl Random {
    fn below(&mut self, max: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or(0) % max
    }

    fn words(&mut self, vocabulary: &[String], n: usize) -> String {
        let pick = |r: &mut Self| {
            let max = if r.below(3) == 0 { 5 } else { vocabulary.len() };
            vocabulary[r.below(max)].clone()
        };
        (0..n).map(|_| pick(self)).collect::<Vec<_>>().join(" ")
    }
}

fn library() -> SearchIndex {
    let (v, mut r) = (vocabulary(), Random(1));
    let mut index = SearchIndex::default();
    for i in 0..5_000 {
        let mut text = String::new();
        for part in ["Verse 1", "Chorus", "Verse 2", "Verse 3", "Bridge"] {
            text.push_str(&format!("[{part}]\n"));
            for _ in 0..4 {
                text.push_str(&r.words(&v, 6));
                text.push('\n');
            }
        }
        let title = r.words(&v, 3);
        let mut s = Song::new(&title, &parse(&text, &ParseOptions::default()));
        s.credits.authors = vec![r.words(&v, 2)];
        s.credits.hymn = Some(HymnNumber {
            book: Some(["TH", "OH", "ZZ"][i % 3].into()),
            number: (i / 3 + 1).to_string(),
        });
        index.put(&s);
    }
    index
}

#[test]
fn a_keystroke_takes_under_50_ms() {
    let index = library();
    assert_eq!(index.len(), 5_000);
    let mut all = Vec::new();
    for typed in [
        "the light of ọlọ́run",
        "olorun and baran",
        "light the shaken miran ruta",
        "TH 202",
        "202",
        "e",
        "zzzz nothing here",
        "",
    ] {
        let chars: Vec<char> = typed.chars().collect();
        for n in (0..=chars.len()).filter(|n| *n > 0 || chars.is_empty()) {
            let q = Query::new(chars[..n].iter().collect::<String>());
            let t = Instant::now();
            let page = index.search(&q);
            all.push((t.elapsed(), page.total, q.text));
        }
    }
    all.sort();
    let (worst, total, text) = all.last().cloned().unwrap_or_default();
    let middle = all[all.len() / 2].0;
    println!(
        "{} keystrokes over 5,000 songs: middle {middle:?}, slowest {worst:?} ({text:?}, {total} found)",
        all.len()
    );
    if !cfg!(debug_assertions) {
        assert!(worst < Duration::from_millis(50), "{worst:?} for {text:?}");
    }
}
