//! Next and Previous with outputs that split verses differently, judged by the pictures: every
//! frame an output sends is compared with reference pictures of known words, drawn here on a
//! stage of its own. What should be on screen after each press comes from the rule, not the app.

use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};

use rhema_core::{AutoKind, ClearMode, Input, LiveVerse, TranslationCode};
use rhema_program::{Pagination, ProgramScene, RuneMeasurer, SceneText, Stage, Theme, scene::Backdrop};
use rhema_ui::data::{RemoteSettings, RemoteState, set_remote};
use rune::{Key, KeyEvent, Mods};

use super::parts::Esther;
use super::*;
use crate::tests::home::Home;

const FIRST: u16 = 5;
const LAST: u16 = 13;

fn esther(v: u16) -> Passage {
    Passage { book: 17, chapter: 8, start: v, end: v }
}

/// What an output shows: a verse and a part of it, or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seen {
    Part(u16, u16),
    /// No words.
    Empty,
    /// None of the pictures it could be.
    Unknown,
}
use Seen::{Empty, Part};

pub(super) struct Reference {
    /// By verse, then part: the words, and the picture.
    parts: BTreeMap<u16, Vec<(String, Vec<u8>)>>,
}

/// Lower thirds with much larger words: most verses need several parts.
fn large() -> Theme {
    let mut t = Theme::lower_thirds();
    t.id = "large".into();
    t.primary.size *= 1.7;
    t.sanitized()
}

/// Draw every part of every verse as `o` should show it.
fn reference(o: &OutputSpec) -> Reference {
    let theme = Arc::new([Theme::classic_dark(), Theme::lower_thirds(), Theme::modern_light(), large()].into_iter().find(|t| t.id == o.theme).unwrap());
    let (width, height) = o.size;
    let mut stage = Stage::new(width, height, None).unwrap();
    let bible = Esther(TranslationCode::new("KJV").unwrap());
    let mut parts = BTreeMap::new();
    for v in FIRST..=LAST {
        let verse = PassageRef::new(17, 8, v).unwrap();
        let text = rhema_core::VerseLookup::text(&bible, &bible.0, verse).unwrap();
        let verses = vec![LiveVerse { verse, primary: text.clone(), secondary: None }];
        let content = LiveContent::Scripture { passage: esther(v), book: None, primary: bible.0.clone(), secondary: None, verses };
        let split = Pagination::compute(&content, &theme, width, height, &RuneMeasurer).unwrap();
        let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let all: Vec<String> = split.primary.iter().flat_map(|p| words(&p.text)).collect();
        assert_eq!(all, words(&text), "{} 8:{v}: every word once, in order", o.theme);
        let pages = split.primary.len();
        let drawn = split.primary.iter().enumerate().map(|(page, p)| {
            let text = SceneText { reference: split.reference.clone(), primary: p.clone(), secondary: None, page, pages };
            let scene = ProgramScene { width, height, theme: theme.clone(), backdrop: Backdrop::Theme, text: Some(text), image: None, stamp: None };
            let mut px = stage.render(Arc::new(scene)).unwrap().bytes;
            let alpha = if o.see_through { AlphaMode::Straight } else { AlphaMode::None };
            rhema_ndi::alpha::from_straight_in_place(&mut px, alpha);
            (p.text.clone(), px)
        });
        parts.insert(v, drawn.collect());
    }
    Reference { parts }
}

impl Reference {
    fn read(&self, px: &[u8]) -> Seen {
        if px.as_chunks::<4>().0.iter().all(|p| p[3] == 0 || p[..3] == [0, 0, 0]) {
            return Empty;
        }
        let hit = self.parts.iter().find_map(|(v, all)| all.iter().position(|(_, want)| want == px).map(|i| Part(*v, i as u16)));
        hit.unwrap_or(Seen::Unknown)
    }
    fn count(&self, v: u16) -> u16 {
        self.parts[&v].len() as u16
    }
}

/// The desk and what each of its outputs can show.
pub(super) struct Room {
    pub d: Desk,
    pub outputs: Vec<(OutputSpec, Reference)>,
    remote: Option<(String, std::net::SocketAddr)>,
    _home: Option<Home>,
}

/// The operator's place: a verse, and a step through it.
pub(super) type Place = (u16, u16);

#[derive(Clone, Copy, Debug)]
pub(super) enum How {
    Buttons,
    Arrows,
    Http,
    Osc,
}

impl Room {
    pub fn new(outputs: Vec<OutputSpec>) -> Room {
        Self::build(outputs, None)
    }

    fn with_remote(outputs: Vec<OutputSpec>) -> Room {
        let home = Home::new();
        let mut r = Self::build(outputs, Some(&home));
        r._home = Some(home);
        r.d.until("settings", |d| d.rt.state.ui.data.loaded);
        r.d.update(|s| {
            // Loading a new profile changes no outputs.
            set_remote(s, RemoteSettings { http: true, osc: true, http_port: 0, osc_port: 0, ..RemoteSettings::default() });
        });
        r.d.until("remote control", |d| matches!(d.rt.state.ui.data.remote_state, RemoteState::On { http: Some(_), osc: Some(_), .. }));
        if let RemoteState::On { http: Some(h), osc: Some(o), .. } = r.d.rt.state.ui.data.remote_state.clone() {
            r.remote = Some((h, o.parse().unwrap()));
        }
        r
    }

    fn build(outputs: Vec<OutputSpec>, home: Option<&Home>) -> Room {
        let bible = Arc::new(Esther(TranslationCode::new("KJV").unwrap()));
        let settings = with(outputs.clone());
        let setup = crate::Setup { bible: Some(bible), data: home.map(Home::config), ..Default::default() };
        let mut d = desk_from(settings, true, setup);
        d.svc.set_themes([large()]);
        d.on_air();
        let outputs = outputs.into_iter().map(|o| (o.clone(), reference(&o))).collect();
        Room { d, outputs, remote: None, _home: None }
    }

    /// The outputs that are on, by the desk's settings.
    pub fn on(&self) -> Vec<&(OutputSpec, Reference)> {
        self.outputs.iter().filter(|(o, _)| self.d.rt.state.outputs.settings.get(o.id).is_some_and(|x| x.enabled)).collect()
    }
    fn steps(&self, v: u16) -> u16 {
        self.on().iter().map(|(_, r)| r.count(v)).max().unwrap()
    }
    /// The rule: through the steps of a verse, then to the next one's first step.
    pub fn after(&self, (v, step): Place, forward: bool) -> Place {
        if forward {
            if step + 1 < self.steps(v) { (v, step + 1) } else { (v + 1, 0) }
        } else if step > 0 {
            (v, step - 1)
        } else {
            (v - 1, self.steps(v - 1) - 1)
        }
    }
    /// What each running output must show there: its own part, staying on its last.
    pub fn wanted(&self, (v, step): Place) -> Vec<Seen> {
        self.on().iter().map(|(_, r)| Part(v, step.min(r.count(v) - 1))).collect()
    }
    /// What each running output's newest real picture shows.
    fn seen(&self) -> Vec<Seen> {
        self.on().iter().map(|(o, r)| self.see(o, r)).collect()
    }
    fn see(&self, o: &OutputSpec, r: &Reference) -> Seen {
        match o.kind {
            OutputKind::Ndi | OutputKind::Omt => self.d.net.last(&o.name).map_or(Seen::Unknown, |s| r.read(&s.pixels)),
            OutputKind::Display => {
                let px = self.d.rt.state.outputs.screens.get(&o.id);
                px.and_then(|p| p.with_rgba(|_, _, px| r.read(px))).unwrap_or(Seen::Unknown)
            }
        }
    }
    /// What each running output's tile on the Outputs screen shows.
    pub fn tiles(&self) -> Vec<Seen> {
        let tile = |o: &OutputSpec| self.d.rt.state.outputs.pictures.get(&o.id);
        self.on().iter().map(|(o, r)| tile(o).and_then(|p| p.with_rgba(|_, _, px| r.read(px))).unwrap_or(Seen::Unknown)).collect()
    }
    /// The settings of `id` changed: it must look different now.
    pub fn draw_references(&mut self, id: u32) {
        for (o, r) in self.outputs.iter_mut().filter(|(o, _)| o.id.0 == id) {
            *r = reference(o);
        }
    }
    fn expect(&mut self, what: &str, want: &[Seen]) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.seen() != want {
            assert!(Instant::now() < end, "{what}: the outputs show {:?}, not {want:?}; the desk is at {:?} {:?}", self.seen(), self.d.rt.state.core.live_passage(), self.d.rt.state.core.live_page());
            std::thread::sleep(Duration::from_millis(3));
            self.d.rt.frame(0.005);
        }
    }
    /// Once everything asked for is drawn, every output shows its part of `at`, and still does a
    /// moment later. (A burst may pass through its own last place on the way.)
    pub fn expect_at(&mut self, what: &str, at: Place) {
        self.d.until("all is drawn", |d| d.rt.state.outputs.control.as_ref().unwrap().is_settled());
        let want = self.wanted(at);
        self.expect(what, &want);
        self.d.run_for(Duration::from_millis(80));
        assert_eq!(self.seen(), want, "{what}: it stays");
    }
    pub fn present(&mut self, v: u16) {
        self.d.act(Action::PresentPassage(esther(v)));
    }
    /// Press without waiting for anything.
    pub fn press(&mut self, how: How, forward: bool) {
        match how {
            How::Buttons => self.d.rt.click(if forward { "live-next" } else { "live-prev" }),
            How::Arrows => {
                self.d.rt.key(KeyEvent { key: if forward { Key::Right } else { Key::Left }, mods: Mods::NONE });
            }
            How::Http => {
                let addr = self.remote.as_ref().unwrap().0.clone();
                let body = format!("{{\"command\":\"{}\"}}", if forward { "bible_next" } else { "bible_prev" });
                let req = format!("POST /api/v1/command HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let sent = std::thread::spawn(move || {
                    let mut c = TcpStream::connect(addr).unwrap();
                    c.write_all(req.as_bytes()).unwrap();
                    let mut out = String::new();
                    c.read_to_string(&mut out).unwrap();
                    out
                });
                while !sent.is_finished() {
                    self.d.rt.frame(0.002);
                    std::thread::sleep(Duration::from_millis(1));
                }
                let answer = sent.join().unwrap();
                assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
            }
            How::Osc => {
                let before = self.place();
                let mut packet = format!("/rhema/{}", if forward { "bible_next" } else { "bible_prev" }).into_bytes();
                packet.resize((packet.len() / 4 + 1) * 4, 0);
                packet.extend(*b",\0\0\0");
                UdpSocket::bind(("127.0.0.1", 0)).unwrap().send_to(&packet, self.remote.as_ref().unwrap().1).unwrap();
                // Nothing answers over OSC.
                self.d.until("the message arrives", |d| (d.rev(), d.rt.state.core.live_page().0) != before);
            }
        }
    }
    fn place(&self) -> (u64, u16) {
        (self.d.rev(), self.d.rt.state.core.live_page().0)
    }
    /// Where the desk is, once it has taken the presses so far: the verse and the step.
    fn desk(&mut self) -> Place {
        self.d.rt.frame(0.0);
        (self.d.rt.state.core.live_passage().map_or(0, |p| p.start), self.d.rt.state.core.live_page().0)
    }
    /// Every feed went through the verses in order: nothing seen twice, and nothing out of turn.
    fn never_went_back(&self, since: Instant) {
        for (o, r) in self.on().into_iter().filter(|(o, _)| o.kind == OutputKind::Ndi) {
            let shots = self.d.net.with(&o.name, |f| f.shots.iter().filter(|s| s.at > since).map(|s| s.pixels.clone()).collect::<Vec<_>>());
            let mut pictures = shots;
            pictures.dedup_by(|a, b| Arc::ptr_eq(a, b));
            let seen: Vec<Seen> = pictures.iter().map(|p| r.read(p)).collect();
            let places: Vec<Place> = seen.iter().map(|s| if let Part(v, p) = s { (*v, *p) } else { panic!("{}: {seen:?}", o.name) }).collect();
            assert!(places.windows(2).all(|w| w[0] < w[1]), "{}: {places:?}", o.name);
        }
    }
}

fn hall() -> OutputSpec {
    OutputSpec { main: true, size: (1280, 720), ..screen(1, "Hall") }
}
fn full() -> OutputSpec {
    ndi(2, "Full NDI", theme::MODERN_LIGHT)
}
fn lower() -> OutputSpec {
    OutputSpec { see_through: true, ..ndi(3, "Lower Thirds", theme::LOWER_THIRDS) }
}
pub(super) fn all_three() -> Vec<OutputSpec> {
    vec![hall(), full(), lower()]
}

#[test]
fn every_control_steps_a_projector_a_full_feed_and_lower_thirds_together() {
    let mut r = Room::with_remote(all_three());
    let n = r.steps(9);
    println!("Esther 8:9 on Lower Thirds:");
    for (i, (words, _)) in r.outputs[2].1.parts[&9].iter().enumerate() {
        println!("  part {} of {n}: {words}", i + 1);
    }
    assert!(n > 1);
    for how in [How::Buttons, How::Arrows, How::Http, How::Osc] {
        r.present(9);
        r.expect(&format!("{how:?}: shown"), &[Part(9, 0), Part(9, 0), Part(9, 0)]);
        for p in 1..n {
            r.press(how, true);
            r.expect(&format!("{how:?}: Next"), &[Part(9, 0), Part(9, 0), Part(9, p)]);
        }
        r.press(how, true);
        r.expect(&format!("{how:?}: Next again"), &[Part(10, 0), Part(10, 0), Part(10, 0)]);
        for p in (0..n).rev() {
            r.press(how, false);
            assert_eq!(r.desk(), (9, p), "the desk knows the part before the outputs have drawn it");
            r.expect(&format!("{how:?}: Previous"), &[Part(9, 0), Part(9, 0), Part(9, p)]);
        }
        r.press(how, false);
        let last = r.steps(8) - 1;
        r.expect(&format!("{how:?}: Previous again"), &[Part(8, 0), Part(8, 0), Part(8, last)]);
        r.expect_at("the end", (8, last));
        println!("{how:?}: whole+whole+part 1..{n}, all on 8:10, back through part {n}..1, all on 8:8");
    }
}

#[test]
fn fast_presses_leave_every_output_at_the_same_place() {
    let mut r = Room::new([all_three(), vec![OutputSpec { see_through: true, ..ndi(4, "Large", "large") }]].concat());
    let total: u16 = (FIRST..=LAST).map(|v| r.steps(v)).sum();
    println!("steps per verse {FIRST}..={LAST}: {:?}", (FIRST..=LAST).map(|v| r.steps(v)).collect::<Vec<_>>());
    let rounds = 40;
    let mut pressed = 0;
    for round in 0..rounds {
        r.present(FIRST);
        r.expect_at("the start", (FIRST, 0));
        let since = Instant::now();
        let mut at = (FIRST, 0);
        // Forward as far as the verses go, in one burst; some rounds draw the desk in between.
        let presses = total - 1 - (round % 4);
        for _ in 0..presses {
            r.press(if round % 2 == 0 { How::Arrows } else { How::Buttons }, true);
            at = r.after(at, true);
            // Some rounds arrive as one burst, before the desk has taken the first of them.
            if round % 3 == 0 {
                assert_eq!(r.desk(), at, "round {round}: no part or verse is skipped");
            }
        }
        assert_eq!(r.desk(), at, "round {round}: no part or verse is skipped");
        pressed += presses;
        r.expect_at(&format!("round {round}: {presses} presses"), at);
        r.never_went_back(since);
        // And back and forth over the split verse, 33 presses in one burst.
        for i in 0..33 {
            let forward = i % 10 > 4;
            r.press(How::Arrows, forward);
            at = r.after(at, forward);
        }
        assert_eq!(r.desk(), at);
        pressed += 33;
        r.expect_at(&format!("round {round}: back and forth"), at);
    }
    println!("{rounds} rounds, {pressed} presses without waiting");
    // What a press costs the desk, over all verses there and back.
    r.present(FIRST);
    let mut worst = Duration::ZERO;
    for i in 0..60 {
        let started = Instant::now();
        r.d.rt.update(|s, _| {
            dispatch(s, if i < 20 { Action::VerseNext } else { Action::VersePrev }, OperatorVia::Ui);
        });
        worst = worst.max(started.elapsed());
    }
    println!("slowest press: {worst:?}");
}

#[test]
fn next_right_after_showing_a_verse_goes_to_its_second_part() {
    let mut r = Room::new(all_three());
    for round in 0..60 {
        r.present(5 + round % 3);
        if round % 2 == 0 {
            r.expect_at("another verse", (5 + round % 3, 0));
        }
        // Both in one go: no output has even heard of the verse yet.
        r.d.rt.update(|s, _| {
            dispatch(s, Action::PresentPassage(esther(9)), OperatorVia::Ui);
            dispatch(s, Action::VerseNext, OperatorVia::Ui);
        });
        assert_eq!(r.desk(), (9, 1));
        r.expect(&format!("round {round}"), &[Part(9, 0), Part(9, 0), Part(9, 1)]);
        // The same from Previous, which begins at the last part.
        r.d.rt.update(|s, _| {
            dispatch(s, Action::PresentPassage(esther(10)), OperatorVia::Ui);
            dispatch(s, Action::VersePrev, OperatorVia::Ui);
            dispatch(s, Action::VersePrev, OperatorVia::Ui);
        });
        let want = r.after(r.after((10, 0), false), false);
        assert_eq!(r.desk(), want);
        r.expect_at(&format!("round {round}, back"), want);
    }
}

#[test]
fn outputs_that_come_go_change_or_fail_mid_verse_never_split_the_room() {
    let set = |r: &mut Room, id: u32, f: &dyn Fn(&mut OutputSpec)| {
        r.d.update(|s| {
            desk::select(s, OutputId(id));
            desk::edit(s, f);
            desk::save(s);
            desk::answer(s, true);
        });
    };
    for round in 0..12 {
        let mut r = Room::new(vec![hall(), full(), lower(), OutputSpec { enabled: false, see_through: true, ..ndi(4, "Late", theme::LOWER_THIRDS) }]);
        // Added at part 2: it joins there, and the next press is the one after.
        r.present(9);
        r.press(How::Arrows, true);
        r.expect_at("part 2", (9, 1));
        set(&mut r, 4, &|o| o.enabled = true);
        r.press(How::Arrows, true);
        let at = r.after((9, 1), true);
        r.expect_at("one was added", at);

        // The one that splits is turned off at part 1: nothing is left to step through.
        r.present(9);
        r.expect_at("again", (9, 0));
        set(&mut r, 4, &|o| o.enabled = false);
        set(&mut r, 3, &|o| o.enabled = false);
        r.expect_at("the others keep the verse", (9, 0));
        r.press(How::Arrows, true);
        assert_eq!(r.desk(), (10, 0), "Next is not held up by an output that is gone");
        r.expect_at("without it", (10, 0));

        // Its theme changes: Next goes by the new one at once.
        set(&mut r, 3, &|o| o.enabled = true);
        set(&mut r, 3, &|o| o.theme = theme::CLASSIC_DARK.into());
        r.present(9);
        set(&mut r, 3, &|o| o.theme = theme::LOWER_THIRDS.into());
        r.press(How::Arrows, true);
        assert_eq!(r.desk(), (9, 1), "round {round}: the new theme's parts count");
        r.expect_at("a new theme", (9, 1));

        // It fails in the middle, while Next is pressed.
        r.d.until("it runs", |d| d.state(3) == OutputState::Live);
        r.d.net.with("Lower Thirds", |f| f.broken = Some("the network went away".into()));
        if round % 2 == 0 {
            r.d.until("it is reported", |d| matches!(d.state(3), OutputState::Error(_)));
        }
        r.press(How::Arrows, true);
        r.press(How::Arrows, true);
        let at = r.desk();
        assert!(at.0 >= 10, "Next is not held up by a failed output: {at:?}");
        let others = |r: &Room| r.seen()[..2].to_vec();
        let want = vec![Part(at.0, 0); 2];
        r.d.until("the others go on together", |_| true);
        let end = Instant::now() + LONG;
        while others(&r) != want {
            assert!(Instant::now() < end, "{:?}, not {want:?}", others(&r));
            r.d.run_for(Duration::from_millis(5));
        }
        // And back: it is where the others are.
        r.d.until("it is reported", |d| matches!(d.state(3), OutputState::Error(_)));
        r.d.net.with("Lower Thirds", |f| f.broken = None);
        r.d.update(|s| desk::retry(s, Some(OutputId(3))));
        r.expect_at("it came back", at);
    }
}

#[test]
fn clear_black_and_live_come_back_to_the_same_part() {
    let mut r = Room::new(all_three());
    r.present(9);
    r.press(How::Arrows, true);
    let at = (9, 1);
    r.expect_at("part 2", at);
    for round in 0..5 {
        r.d.act(Action::ClearModeSet(ClearMode::Black));
        r.d.rt.click("clear");
        r.expect("cleared", &[Empty; 3]);
        r.d.rt.click("clear");
        r.expect_at(&format!("round {round}: the verse is back"), at);
        r.d.act(Action::Black);
        r.expect("Black", &[Empty; 3]);
        r.d.act(Action::Black);
        r.expect_at("Black is off", at);
        r.d.act(Action::LiveSet(false));
        r.d.run_for(Duration::from_millis(60));
        assert!(!r.seen().contains(&Part(9, 1)), "off air");
        r.d.act(Action::LiveSet(true));
        r.expect_at("LIVE is on again", at);
        // Without waiting for the outputs in between.
        r.d.rt.click("clear");
        r.d.rt.click("clear");
        r.expect_at("both at once", at);
    }
    r.press(How::Arrows, true);
    let next = r.after(at, true);
    r.expect_at("and Next goes on from there", next);
}

#[test]
fn a_newly_heard_verse_starts_every_output_at_part_one() {
    let mut r = Room::new(all_three());
    r.d.act(Action::AutoSet(true));
    for round in 0..5 {
        let hear = |r: &mut Room, v| {
            let (session, seen) = (r.d.rt.state.core.session, r.d.rt.state.core.seen());
            r.d.update(|s| {
                rhema_ui::apply(s, Input::Detected { passage: esther(v), kind: AutoKind::Detection, session, seen });
            });
        };
        r.present(9);
        r.press(How::Arrows, true);
        r.expect_at("part 2 of 8:9", (9, 1));
        hear(&mut r, 11);
        r.expect_at(&format!("round {round}: 8:11 was heard"), (11, 0));
        hear(&mut r, 9);
        r.expect_at("8:9 was heard", (9, 0));
    }
}

#[test]
fn one_output_alone_follows_the_same_rule() {
    for (what, one) in [("only Lower Thirds", OutputSpec { main: true, ..lower() }), ("only a projector", hall())] {
        let mut r = Room::new(vec![one]);
        r.present(8);
        let mut at = (8, 0);
        r.expect_at(what, at);
        for forward in [true, true, true, true, false, false, false, false, false] {
            r.press(How::Arrows, forward);
            at = r.after(at, forward);
            r.expect_at(what, at);
        }
        println!("{what}: Esther 8:9 has {} part(s)", r.steps(9));
    }
}
