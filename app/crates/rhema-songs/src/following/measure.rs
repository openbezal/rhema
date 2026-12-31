//! How well the follower does on made-up singing. Run it to see the table:
//!
//! `cargo test --release -p rhema-songs --offline full_measure -- --ignored --nocapture`
//!
//! The songs were written for this. The singers, the late and unfinished text and the wrong words
//! are all simulated, so the numbers compare versions of the follower with each other. They say
//! nothing about real singing.

use super::*;

const LANTERN: &[(&str, &str)] = &[
    ("v1", "When evening leans against the door\nand all my lamps are burning low\nYou walk the length of every floor\nand tell me what I need to know"),
    ("pre", "I will not be afraid tonight\nI will not turn my face away"),
    ("c1", "You are the lantern on my road\nYou are the fire that will not die"),
    ("+c2", "You take the weight, You share the load\nYou are the lantern on my road"),
    ("v2", "When winter settles on the field\nand nothing green is left to see\nthe seed You buried is not sealed\nit waits for You to set it free"),
    ("br", "Shine, shine, over the water\nshine, shine, over the town"),
    ("+br2", "Shine, shine, on son and daughter\ntill every wall comes down"),
];
const HARBOUR: &[(&str, &str)] = &[
    ("v1", "Bring in the boats, the storm is near\nThe harbour bell is ringing"),
    ("+v1b", "The Captain calls for all to hear\nand over the waves He is singing"),
    ("c", "Safe, safe, safe in the harbour\nheld by the hand of my Lord"),
    ("v2", "Bring in the nets, the day is done\nthe tables have been laid"),
    ("+v2b", "There is a chair for everyone\nand all the bills are paid"),
    ("t", "Held by the hand\nheld by the hand of my Lord"),
];
/// No score was tuned on these two songs. That going back to the start of a part is likelier than to
/// its middle was added after seeing results on them too.
const ORCHARD: &[(&str, &str)] = &[
    ("v1", "Someone planted trees before me\nSomeone dug this stubborn ground\nNow the branches lean with glory\nfruit enough to pass around"),
    ("c", "Thank You for the rain, thank You for the sun\nThank You for the work before it was begun"),
    ("v2", "Someone prayed when I was wandering\nSomeone left a light for me\nNow I bring my own small offering\nto the root of every tree"),
    ("v3", "Teach me how to plant for others\nshade that I may never know\nsisters, children, friends and brothers\nresting where the rivers flow"),
    ("b", "Let it grow, let it grow\nlet it cover all the land"),
];
const THRONE: &[(&str, &str)] = &[
    ("v1", "Who can measure out the oceans\nin the hollow of His palm\nWho can speak to wind and thunder\nand the thunder falls to calm"),
    ("c1", "Only You, only You\nEvery crown belongs to You"),
    ("+c2", "Only You, only You\nNothing else will ever do"),
    ("v2", "Who would leave a throne of splendour\nfor a stable and a cross\nWho would call the broken children\nand would carry all their loss"),
    ("e", "Every crown, every crown\nwe lay them down before You"),
];

/// The words and whether they begin a part: `+` marks a slide that goes on with the one before.
fn slide(s: &Service, name: &str) -> (&'static str, bool) {
    s.song.iter().find(|p| p.0.trim_start_matches('+') == name).map(|p| (p.1, !p.0.starts_with('+'))).unwrap()
}

/// What is sung, and what the running order of the slides says.
struct Service {
    song: &'static [(&'static str, &'static str)],
    order: &'static str,
    /// `~n` is n seconds of music; `!` is someone talking.
    sung: &'static str,
}

const TUNED: &[Service] = &[
    Service { song: LANTERN, order: "v1 pre c1 c2 v2 pre c1 c2 br br2 c1 c2", sung: "v1 pre c1 c2 ~9 v2 pre c1 c2 br br2 c1 c2" },
    Service { song: LANTERN, order: "v1 pre c1 c2 v2 pre c1 c2 br br2 c1 c2", sung: "~8 v1 pre c1 c2 c1 c2 v2 pre c1 c2 ~20 br br2 br br2 c1 c2 ! c1 c2" },
    Service { song: HARBOUR, order: "v1 v1b c v2 v2b c t", sung: "v1 v1b c v2 v2b c t" },
    Service { song: HARBOUR, order: "v1 v1b c v2 v2b c t", sung: "v1 v1b c c ! v2 v2b c c t t c t" },
];
const UNSEEN: &[Service] = &[
    Service { song: ORCHARD, order: "v1 c v2 c v3 c b c", sung: "v1 c v2 c v3 c b c" },
    Service { song: ORCHARD, order: "v1 c v2 c v3 c b c", sung: "~6 v1 c c ! v2 c ~15 b b c v3 c" },
    Service { song: THRONE, order: "v1 c1 c2 v2 c1 c2 e c1 c2", sung: "v1 c1 c2 ~10 v2 c1 c2 e c1 c2" },
    Service { song: THRONE, order: "v1 c1 c2 v2 c1 c2 e c1 c2", sung: "v1 c1 c2 c1 c2 ! c1 c2 e e c1 c2" },
];

const TALK: &[&str] = &[
    "somebody give him praise this morning if you know that he has been good to you lift your hands wherever you are",
    "father we thank you for this day we thank you for every family here and we ask that you would meet with us now in jesus name",
    "come on church let us sing that one more time I want to hear every voice in this room turn with me later to john chapter three",
];

/// A small random generator, so every run is the same.
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn under(&mut self, n: usize) -> usize {
        (self.roll() * n as f32) as usize % n
    }
}

/// A word as speech-to-text might get it wrong: near in sound, another word, or not at all.
fn misheard(d: &mut Dice, word: &str) -> Vec<String> {
    const OTHER: &[&str] = &["the", "and", "a", "you", "love", "see", "now", "one", "his", "oh", "way", "there", "down", "time"];
    match d.under(10) {
        0..=2 => Vec::new(),
        3..=5 => vec![OTHER[d.under(OTHER.len())].into()],
        6 => vec![word.into(), OTHER[d.under(OTHER.len())].into()],
        _ => {
            let mut c: Vec<char> = word.chars().collect();
            let at = d.under(c.len());
            c[at] = match c[at] {
                'a' | 'e' | 'i' | 'o' | 'u' => ['a', 'e', 'i', 'o', 'u'][d.under(5)],
                'l' => 'n', 'n' => 'm', 'm' => 'n', 'b' => 'p', 'p' => 'b', 'd' => 't', 't' => 'd', 'g' => 'k', 'k' => 'g', 'v' => 'f', 'f' => 'v', 's' => 'z', x => x,
            };
            if d.roll() < 0.3 {
                c.push('s');
            }
            vec![c.into_iter().collect()]
        }
    }
}

struct Sung {
    word: String,
    at: u64,
    /// The words of the slide it is from, and `None` when talking.
    slide: Option<&'static str>,
    ends_line: bool,
}

struct Said {
    came: u64,
    utterance: u64,
    text: String,
    is_final: bool,
    span: (u64, u64),
}

/// The words with their times, and each slide's words with when its singing starts and ends.
type Part = (&'static str, u64, u64);
fn perform(s: &Service, d: &mut Dice, wrong: f32) -> (Vec<Sung>, Vec<Part>) {
    let (mut now, mut words, mut parts) = (2_000u64, Vec::new(), Vec::new());
    let per_word = 380 + d.under(260) as u64;
    for step in s.sung.split(' ') {
        if let Some(secs) = step.strip_prefix('~') {
            now += secs.parse::<u64>().unwrap() * 1_000;
            continue;
        }
        let (text, slide) = if step == "!" { (TALK[d.under(TALK.len())], None) } else { (slide(s, step).0, Some(slide(s, step).0)) };
        let from = now;
        for line in text.lines() {
            let line = fold(line);
            let n = line.split(' ').count();
            for (i, w) in line.split(' ').enumerate() {
                let heard = if d.roll() < wrong { misheard(d, w) } else { vec![w.to_owned()] };
                let last = i + 1 == n;
                let spoken = if slide.is_none() { 330 } else { per_word };
                now += if last && slide.is_some() { spoken * 2 } else { spoken };
                words.extend(heard.into_iter().map(|word| Sung { word, at: now, slide, ends_line: false }));
                if last && let Some(w) = words.last_mut() {
                    w.ends_line = true;
                }
            }
            now += 300;
        }
        if let Some(s) = slide {
            parts.push((s, from, now));
        }
    }
    (words, parts)
}

/// What speech-to-text says about it: unfinished text every 400 ms, about half a second late, and
/// a final after about every line or two.
fn transcribe(words: &[Sung], d: &mut Dice) -> Vec<Said> {
    let mut out: Vec<Said> = Vec::new();
    let (mut first, mut utterance) = (0, 1);
    for i in 0..words.len() {
        let long = i + 1 - first;
        let gap = words.get(i + 1).is_none_or(|n| n.at > words[i].at + 2_500);
        let ends = gap || long >= 14 || (words[i].ends_line && long >= 4 && d.roll() < 0.7);
        let text = |n: usize| words[first..n].iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" ");
        let late = 350 + d.under(400) as u64;
        let span = (words[first].at.saturating_sub(400), words[i].at);
        if ends {
            out.push(Said { came: words[i].at + late + 400, utterance, text: text(i + 1), is_final: true, span });
            (first, utterance) = (i + 1, utterance + 1);
        } else if out.last().is_none_or(|l| l.is_final || words[i].at + late >= l.came + 400) {
            let mut text = text(i + 1);
            // The newest word is often cut short and put right with the next text.
            if d.roll() < 0.2 {
                let keep = text.char_indices().nth_back(1).map_or(text.len(), |(at, _)| at);
                text.truncate(keep);
            }
            out.push(Said { came: words[i].at + late, utterance, text, is_final: false, span });
        }
    }
    // Text comes in order.
    let mut latest = 0;
    for s in &mut out {
        latest = latest.max(s.came);
        s.came = latest;
    }
    out
}

#[derive(Default, Debug, Clone, Copy)]
struct Score {
    /// The slide was on by a second into its first line.
    right: usize,
    late: usize,
    /// How late, together.
    late_ms: u64,
    missed: usize,
    /// Sung where the running order did not say so: only hearing it can tell.
    turns: usize,
    turns_late_ms: u64,
    turns_missed: usize,
    /// Words that were not being sung and were not next.
    wrong: usize,
    /// The words being sung went away more than 3 s before their end.
    early: usize,
    moves: usize,
}

fn run(s: &Service, wrong: f32, seed: u64) -> Score {
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let order: Vec<_> = s.order.split(' ').map(|n| slide(s, n)).collect();
    let slides: Vec<&str> = order.iter().map(|p| p.0).collect();
    let (words, parts) = perform(s, &mut d, wrong);
    let said = transcribe(&words, &mut d);
    assert!(words.iter().any(|w| w.slide.is_some()));
    let all: Vec<Slide> = order.iter().map(|&(words, begins_part)| Slide { words, sung: true, begins_part }).collect();
    let mut f = Follower::new(&all, 0, 0);
    // (when, words on screen, slide)
    let mut screen = vec![(0u64, slides[0], 0usize)];
    for t in &said {
        if let Some(m) = f.heard(t.utterance, &t.text, t.is_final, t.span, t.came) {
            f.moved(m.slide, t.came);
            screen.push((t.came, slides[m.slide], m.slide));
        }
    }
    let mut score = Score { moves: screen.len() - 1, ..Score::default() };
    let on = |at: u64| screen.iter().rev().find(|x| x.0 <= at).unwrap_or(&screen[0]);
    let mut place = 0;
    for (i, &(text, from, to)) in parts.iter().enumerate() {
        if i == 0 {
            continue;
        }
        let planned = slides.get(place + 1) == Some(&text);
        place = if planned { place + 1 } else { (0..slides.len()).filter(|&n| slides[n] == text).min_by_key(|&n| n.abs_diff(place)).unwrap() };
        let since = if on(from).1 == text { Some(0) } else { screen.iter().find(|x| x.0 > from && x.0 < to && x.1 == text).map(|x| x.0 - from) };
        match (since, planned) {
            (Some(ms), true) if ms <= 1_000 => score.right += 1,
            (Some(ms), true) => {
                score.late += 1;
                score.late_ms += ms;
            }
            (None, true) => score.missed += 1,
            (Some(ms), false) => {
                score.turns += 1;
                score.turns_late_ms += ms;
            }
            (None, false) => {
                score.turns += 1;
                score.turns_missed += 1;
            }
        }
    }
    for x in &screen[1..] {
        let now = parts.iter().position(|p| x.0 < p.2 + 900).unwrap_or(parts.len() - 1);
        let (text, _, to) = parts[now];
        if x.1 == text || (now > 0 && parts[now - 1].0 == x.1 && x.0 < parts[now].1 + 1_500) {
            continue;
        }
        // Going on in order is what the running order asks for, even when the singers then repeat.
        let next = slides.iter().enumerate().any(|(n, w)| *w == text && slides.get(n + 1) == Some(&x.1));
        if !next && parts.get(now + 1).is_none_or(|p| p.0 != x.1) {
            score.wrong += 1;
        } else if x.0 + 3_000 < to {
            score.early += 1;
        }
    }
    score
}

fn add(a: Score, b: Score) -> Score {
    Score {
        right: a.right + b.right,
        late: a.late + b.late,
        late_ms: a.late_ms + b.late_ms,
        missed: a.missed + b.missed,
        turns: a.turns + b.turns,
        turns_late_ms: a.turns_late_ms + b.turns_late_ms,
        turns_missed: a.turns_missed + b.turns_missed,
        wrong: a.wrong + b.wrong,
        early: a.early + b.early,
        moves: a.moves + b.moves,
    }
}

fn total(services: &[Service], wrong: f32, times: u64) -> Score {
    services.iter().flat_map(|s| (1..=times).map(move |seed| run(s, wrong, seed))).fold(Score::default(), add)
}

#[test]
fn it_does_as_well_as_when_it_was_written() {
    measure(&[0.1, 0.25], 6);
}

#[test]
#[ignore = "takes a minute"]
fn full_measure() {
    measure(&[0.0, 0.1, 0.25, 0.4, 0.55], 50);
}

fn measure(rates: &[f32], times: u64) {
    let secs = |ms: u64, n: usize| ms as f32 / 1000.0 / n.max(1) as f32;
    println!("songs   words wrong | in order: on time  late (s)     never | turns  shown after (s)  never | moves  too early  wrong");
    for (name, services) in [("tuned", TUNED), ("unseen", UNSEEN)] {
        for &wrong in rates {
            let s = total(services, wrong, times);
            let planned = s.right + s.late + s.missed;
            println!(
                "{name:7} {:>4.0} %      | {:>5} of {planned}  {:>4} ({:.1})  {:>4} | {:>4}  {:.1}              {:>4} | {:>5}  {:>4}       {:>4}",
                wrong * 100.0, s.right, s.late, secs(s.late_ms, s.late), s.missed, s.turns, secs(s.turns_late_ms, s.turns - s.turns_missed), s.turns_missed, s.moves, s.early, s.wrong
            );
            // What it did when it was written, with some room.
            if wrong <= 0.25 {
                assert!(s.right * 100 >= planned * 80, "{name} {wrong}: {s:?}");
                assert!(s.wrong * 100 <= s.moves * 4, "{name} {wrong}: {s:?}");
            }
        }
    }
}

#[test]
fn a_word_takes_no_time_worth_noticing() {
    // The longest song the library allows is far shorter than this.
    let slides: Vec<Slide> = LANTERN.iter().cycle().take(120).map(|p| Slide { words: p.1, sung: true, begins_part: true }).collect();
    let mut f = Follower::new(&slides, 0, 0);
    let began = std::time::Instant::now();
    for n in 0..20 {
        f.heard(n, "you are the lantern on my road you are the fire that will not die", false, (0, 0), n * 500);
    }
    let each = began.elapsed() / 20;
    println!("{} words of song: {each:?} for each text", f.song.words.len());
    assert!(each.as_millis() < 200, "{each:?}, unoptimised");
}
