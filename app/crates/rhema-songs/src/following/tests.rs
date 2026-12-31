//! The words in these tests were written for them.

use super::*;

const V1: &str = "The river sings a song of grace\nand every stone replies";
const CH: &str = "Sing on, sing on, you hills of light\nthe King is passing by";
const V2: &str = "The valley wakes to hear Your voice\nand lifts its weary eyes";
const BR: &str = "Open the gates, open the gates\nlet the thirsty come and drink";

/// Verse 1, chorus, verse 2, chorus, instrumental, bridge, chorus, Blank.
fn song() -> Vec<Slide<'static>> {
    let s = |words| Slide { words, sung: true, begins_part: true };
    vec![s(V1), s(CH), s(V2), s(CH), Slide { words: "Instrumental", sung: false, begins_part: true }, s(BR), s(CH), s("")]
}

struct Singers {
    f: Follower,
    now: u64,
    utterance: u64,
    moves: Vec<(usize, Kind)>,
}

impl Singers {
    fn at(slide: usize) -> Self {
        Self { f: Follower::new(&song(), slide, 0), now: 0, utterance: 0, moves: Vec::new() }
    }
    /// Word by word, half a second each, then final. Moves are done as they come.
    fn sing(&mut self, text: &str) -> &mut Self {
        self.utterance += 1;
        let words: Vec<&str> = text.split_whitespace().collect();
        let start = self.now;
        for n in 1..=words.len() + 1 {
            let is_final = n > words.len();
            self.now += 500;
            if let Some(m) = self.f.heard(self.utterance, &words[..n.min(words.len())].join(" "), is_final, (start, self.now), self.now) {
                self.f.moved(m.slide, self.now);
                self.moves.push((m.slide, m.kind));
            }
        }
        self
    }
    fn lines(&mut self, text: &str) -> &mut Self {
        text.lines().for_each(|l| {
            self.sing(l);
        });
        self
    }
    fn press(&mut self, slide: usize) -> &mut Self {
        self.f.operator_moved(slide, self.now);
        self
    }
    fn wait(&mut self, ms: u64) -> &mut Self {
        self.now += ms;
        self
    }
    fn state(&self) -> State {
        self.f.state(self.now)
    }
}

#[test]
fn it_goes_through_the_song_in_order_and_stops_at_the_end() {
    let mut s = Singers::at(0);
    assert_eq!(s.state(), State::Waiting);
    s.lines(V1).lines(CH).lines(V2).lines(CH).lines(BR).lines(CH);
    let order: Vec<usize> = s.moves.iter().map(|m| m.0).collect();
    assert_eq!(order, [1, 2, 3, 5, 6], "over the instrumental, and never to Blank");
    assert_eq!(s.state(), State::Following);
}

#[test]
fn the_next_slide_comes_while_the_last_line_is_sung() {
    let mut s = Singers::at(0);
    s.sing("the river sings a song of grace");
    assert_eq!(s.f.shown(), 0);
    let start = s.now;
    assert_eq!(s.f.heard(9, "and", false, (start, start), start), None);
    let m = s.f.heard(9, "and every", false, (start, start), start).unwrap();
    assert_eq!((m.slide, m.kind), (1, Kind::Next));
    assert!(m.confidence > 0.6, "{m:?}");
}

#[test]
fn the_chorus_again_goes_back_and_then_on() {
    let mut s = Singers::at(1);
    s.lines(CH).lines(CH).lines(V2);
    assert_eq!(s.moves.iter().map(|m| m.0).collect::<Vec<_>>(), [2, 1, 2, 3]);
}

#[test]
fn a_verse_left_out_is_jumped_over() {
    let mut s = Singers::at(1);
    s.lines(CH).lines(BR);
    assert_eq!(s.moves.last(), Some(&(6, Kind::Next)));
    assert!(s.moves.contains(&(5, Kind::Ahead)), "{:?}", s.moves);
}

#[test]
fn wrong_words_do_not_stop_it() {
    let mut s = Singers::at(0);
    s.sing("the reefer sinks a son of grays").sing("and every stoned reply");
    assert_eq!(s.f.shown(), 1);
    s.sing("seeing on sing along you hills of night").sing("the king is passing buy");
    assert_eq!(s.f.shown(), 2);
}

#[test]
fn talking_moves_nothing_and_says_so() {
    let mut s = Singers::at(1);
    s.lines(CH);
    s.moves.clear();
    s.sing("thank you everybody it is so good to have you with us in church this morning");
    s.sing("before we carry on would you greet the person next to you and tell them welcome");
    assert_eq!(s.moves, []);
    assert_eq!(s.state(), State::Lost);
    s.lines(V2);
    assert_eq!((s.f.shown(), s.state()), (3, State::Following));
}

#[test]
fn a_few_other_words_make_it_unsure_and_silence_is_only_waiting() {
    let mut s = Singers::at(2);
    s.sing("the valley wakes to hear your voice");
    assert_eq!(s.state(), State::Following);
    assert_eq!(s.wait(7_000).state(), State::Waiting);
    s.sing("everybody clap those hands together now come on let me hear you shout");
    assert_eq!((s.state(), s.f.shown()), (State::Unsure, 2));
}

#[test]
fn the_operator_is_never_undone() {
    // On to the chorus while the verse is still being sung.
    let mut s = Singers::at(0);
    s.sing("the river sings a song of grace").press(1).lines(V1);
    assert_eq!(s.moves, []);
    s.lines(CH);
    assert_eq!(s.f.shown(), 2);
    // To the bridge in the middle of a line: the rest of that line changes nothing.
    let mut s = Singers::at(2);
    let t = s.now;
    s.f.heard(1, "the valley wakes to", false, (t, t), t);
    s.press(5);
    assert_eq!(s.f.heard(1, "the valley wakes to hear your voice", false, (t, t), t + 900), None);
    s.utterance = 1;
    s.sing("and lifts its weary eyes");
    assert_eq!(s.f.shown(), 5);
    s.lines(BR);
    assert_eq!(s.moves, [(6, Kind::Next)]);
}

#[test]
fn after_a_wrong_press_it_finds_the_singers_again() {
    let mut s = Singers::at(1);
    s.press(5).wait(3_000).lines(V2).lines(CH);
    assert!(s.f.shown() == 5 || s.moves.first() == Some(&(3, Kind::Back)), "{:?}", s.moves);
    assert!(!s.moves.is_empty(), "it went on from the singers in the end");
}

#[test]
fn corrected_and_repeated_text_counts_once() {
    let mut s = Singers::at(0);
    let mut hear = |u, text: &str, last, now| s.f.heard(u, text, last, (0, now), now);
    assert_eq!(hear(1, "sing on sing on", false, 500), None, "said once, unfinished");
    assert_eq!(hear(1, "the river sings", false, 900), None);
    assert_eq!(hear(1, "the river sings a song of grace", true, 2_000), None);
    assert_eq!(hear(1, "sing on sing on you hills of light", true, 2_500), None, "a finished text is not taken twice");
}

#[test]
fn empty_and_unsung_songs_are_left_alone() {
    let mut f = Follower::new(&[], 0, 0);
    assert_eq!(f.heard(1, "sing on", true, (0, 1), 1), None);
    let mut f = Follower::new(&[Slide { words: "Title", sung: false, begins_part: true }, Slide { words: "", sung: true, begins_part: true }], 7, 0);
    assert_eq!(f.heard(1, "title title title title", true, (0, 1), 1), None);
    f.operator_moved(99, 5);
    assert_eq!(f.heard(2, "title", true, (0, 1), 6), None);
}

#[test]
fn from_the_title_it_goes_to_the_first_line() {
    let slides = [Slide { words: "Hills of Light", sung: false, begins_part: true }, Slide { words: V1, sung: true, begins_part: true }, Slide { words: CH, sung: true, begins_part: true }];
    let mut f = Follower::new(&slides, 0, 0);
    let m = f.heard(1, "the river sings a song", false, (0, 0), 2_000).unwrap();
    assert_eq!((m.slide, m.kind), (1, Kind::Next));
}
