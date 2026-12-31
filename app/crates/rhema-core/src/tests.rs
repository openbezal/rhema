//! Reducer tests: Present / Preview / Clear / Black / Queue / Follow × Auto / intent precedence.

mod pages;
mod songs;

use std::collections::HashMap;
use std::sync::Arc;

use crate::*;

/// A tiny Bible: John 3 has 36 verses, John 4 has 54, John 21 has 25; KJV has all, YOR lacks 3:17.
struct Fake { texts: HashMap<(String, PassageRef), Arc<str>> }
impl Fake {
    fn new() -> Self {
        let mut texts = HashMap::new();
        for code in ["KJV", "YOR"] {
            for (ch, max) in [(3u16, 36u16), (4, 54), (21, 25)] {
                for v in 1..=max {
                    if code == "YOR" && ch == 3 && v == 17 { continue; }
                    texts.insert((code.to_string(), PassageRef { book: 43, chapter: ch, verse: v }), Arc::from(format!("{code} {ch}:{v}")));
                }
            }
        }
        Self { texts }
    }
}
impl VerseLookup for Fake {
    fn text(&self, code: &TranslationCode, v: PassageRef) -> Option<Arc<str>> { self.texts.get(&(code.as_str().to_string(), v)).cloned() }
    fn max_verse(&self, book: u8, ch: u16) -> Option<u16> {
        (book == 43).then_some(()).and(match ch { 3 => Some(36), 4 => Some(54), 21 => Some(25), _ => None })
    }
    fn has_translation(&self, c: &TranslationCode) -> bool { matches!(c.as_str(), "KJV" | "YOR") }
}

fn kjv() -> TranslationCode { TranslationCode::new("KJV").unwrap() }
fn j(ch: u16, v: u16) -> Passage { Passage::verse(PassageRef::new(43, ch, v).unwrap()) }
const UI: Source = Source::Operator(OperatorVia::Ui);
fn act(c: &mut Core, b: &Fake, a: Action) -> (Outcome, Vec<Effect>) { c.apply(Input::Action { action: a, source: UI }, b) }

#[test]
fn click_previews_and_present_goes_live_with_one_render() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let (o, fx) = act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    assert_eq!(o, Outcome::Applied);
    assert!(fx.is_empty(), "preview never renders the program");
    assert_eq!(c.live_passage(), None);
    let (o, fx) = act(&mut c, &b, Action::PresentPreview);
    assert_eq!(o, Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    assert_eq!(fx.len(), 1);
    match &c.live.content { LiveContent::Scripture { verses, .. } => assert_eq!(&*verses[0].primary, "KJV 3:16"), _ => panic!() }
}

#[test]
fn unknown_verse_is_rejected_not_blank() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let (o, fx) = act(&mut c, &b, Action::PresentPassage(j(4, 60)));
    assert!(matches!(o, Outcome::Rejected(_)));
    assert!(fx.is_empty());
    assert_eq!(c.live.rev, PresentRev(0));
}

#[test]
fn next_crosses_chapters_and_stops_at_book_end() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 36)));
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_passage(), Some(j(4, 1)));
    act(&mut c, &b, Action::VersePrev);
    assert_eq!(c.live_passage(), Some(j(3, 36)));
    act(&mut c, &b, Action::PresentPassage(j(21, 25)));
    assert_eq!(act(&mut c, &b, Action::VerseNext).0, Outcome::NoOp("End of book"));
}

#[test]
fn next_after_a_range_starts_after_its_last_verse() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let range = Passage::range(PassageRef::new(43, 3, 16).unwrap(), 18).unwrap();
    act(&mut c, &b, Action::PresentPassage(range));
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_passage(), Some(j(3, 19)));
}

#[test]
fn clear_bumps_rev_and_black_keeps_live_underneath() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::Black);
    assert!(c.black);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    let rev = c.live.rev;
    act(&mut c, &b, Action::Clear);
    assert!(c.live.rev > rev);
    assert_eq!(c.live_passage(), None);
    assert_eq!(act(&mut c, &b, Action::Clear).0, Outcome::NoOp("already cleared"));
}

#[test]
fn showing_a_verse_lifts_black_and_clear() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    for show in [Action::PresentPreview, Action::PresentPassage(j(3, 17)), Action::VerseNext] {
        act(&mut c, &b, Action::Clear);
        act(&mut c, &b, Action::Black);
        assert!(c.black);
        assert_eq!(act(&mut c, &b, show).0, Outcome::Applied);
        assert!(!c.black);
        assert!(c.live_passage().is_some());
    }
    // A verse that cannot be shown leaves Black alone.
    act(&mut c, &b, Action::Black);
    assert!(matches!(act(&mut c, &b, Action::PresentPassage(j(4, 60))).0, Outcome::Rejected(_)));
    assert!(c.black);
}

#[test]
fn auto_never_lifts_black() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::AutoSet(true));
    act(&mut c, &b, Action::Black);
    assert_eq!(detect_now(&mut c, &b, j(3, 16)), Outcome::Applied);
    assert!(c.black);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn clear_remembers_what_it_took_off() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::Clear);
    assert!(c.shows_cleared() && c.can_restore());
    act(&mut c, &b, Action::Clear);
    assert_eq!(c.live_passage(), None, "Clear twice still means clear");
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    assert!(!c.can_restore());
}

#[test]
fn going_live_without_outputs_asks_first() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    assert!(matches!(act(&mut c, &b, Action::LiveToggle).0, Outcome::NeedsConfirm(_)));
    assert!(!c.on_air);
    c.apply(Input::Confirmed(Action::LiveToggle), &b);
    assert!(c.on_air);
}

#[test]
fn going_live_seeds_live_from_preview() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    act(&mut c, &b, Action::LiveSet(true));
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn going_live_after_explicit_clear_stays_clear() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::Clear);
    act(&mut c, &b, Action::PreviewSet(j(3, 17)));
    act(&mut c, &b, Action::LiveSet(true));
    assert_eq!(c.live_passage(), None);
}

#[test]
fn queue_dedups_and_steps_from_live() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    for v in [16, 17, 18] { act(&mut c, &b, Action::PreviewSet(j(3, v))); act(&mut c, &b, Action::QueueAdd); }
    act(&mut c, &b, Action::PreviewSet(j(3, 17)));
    assert_eq!(act(&mut c, &b, Action::QueueAdd).0, Outcome::NoOp("already in the queue"));
    assert_eq!(c.queue.len(), 3);
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    act(&mut c, &b, Action::QueueNext);
    assert_eq!(c.live_passage(), Some(j(3, 18)));
    assert_eq!(act(&mut c, &b, Action::QueueNext).0, Outcome::NoOp("end of queue"));
}

fn detect_now(c: &mut Core, b: &Fake, p: Passage) -> Outcome { let seen = c.seen(); detect(c, b, p, seen) }

fn detect(c: &mut Core, b: &Fake, p: Passage, seen: Seen) -> Outcome {
    c.apply(Input::Detected { passage: p, kind: AutoKind::Detection, session: c.session, seen }, b).0
}

#[test]
fn follow_and_auto_table() {
    let b = Fake::new();
    // off/off: nothing moves
    let mut c = Core::new(kjv());
    assert_eq!(detect_now(&mut c, &b, j(3, 16)), Outcome::NoOp("Follow and Auto are off"));
    assert_eq!((c.preview, c.live_passage()), (None, None));
    // follow only: preview moves, live untouched
    let mut c = Core::new(kjv()); c.follow = true;
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!((c.preview, c.live_passage()), (Some(j(3, 16)), None));
    // auto only: live moves, preview untouched
    let mut c = Core::new(kjv()); c.auto = true;
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!((c.preview, c.live_passage()), (None, Some(j(3, 16))));
    assert!(!c.live.by_operator);
    // both
    let mut c = Core::new(kjv()); c.auto = true; c.follow = true;
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!((c.preview, c.live_passage()), (Some(j(3, 16)), Some(j(3, 16))));
}

#[test]
fn automatic_never_overrides_a_later_operator_decision() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.auto = true;
    act(&mut c, &b, Action::PresentPassage(j(3, 1)));
    let seen = c.seen();
    act(&mut c, &b, Action::Clear); // operator clears after the detection was produced
    assert_eq!(detect(&mut c, &b, j(3, 16), seen), Outcome::NoOp("operator acted since"));
    assert_eq!(c.live_passage(), None);
    // a fresh detection produced after the clear may present
    let seen = c.seen();
    assert_eq!(detect(&mut c, &b, j(3, 16), seen), Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn stale_session_and_unverified_detections_are_dropped() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.auto = true;
    let seen = c.seen();
    let r = c.apply(Input::Detected { passage: j(3, 16), kind: AutoKind::Detection, session: SessionRev(9), seen }, &b).0;
    assert_eq!(r, Outcome::NoOp("stale session"));
    assert_eq!(detect_now(&mut c, &b, j(4, 60)), Outcome::NoOp("no verified text"));
}

#[test]
fn translation_change_re_resolves_live_and_secondary_never_blocks_primary() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::SecondarySet(Some(TranslationCode::new("YOR").unwrap())));
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    match &c.live.content { LiveContent::Scripture { verses, .. } => { assert_eq!(&*verses[0].primary, "KJV 3:17"); assert!(verses[0].secondary.is_none()); } _ => panic!() }
    act(&mut c, &b, Action::SecondarySet(None));
    act(&mut c, &b, Action::TranslationSet(TranslationCode::new("YOR").unwrap()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::TranslationSet(kjv()));
    match &c.live.content { LiveContent::Scripture { verses, primary, .. } => { assert_eq!(primary.as_str(), "KJV"); assert_eq!(&*verses[0].primary, "KJV 3:16"); } _ => panic!() }
    assert!(matches!(act(&mut c, &b, Action::SecondarySet(Some(kjv()))).0, Outcome::Rejected(_)));
}

// ---- feeds, transcript and the newer actions ----

fn card(p: Passage, conf: u16) -> CardIn { CardIn { passage: p, score: Score::Confidence(conf), heard: None, reason: None } }
fn at(c: &mut Core, b: &Fake, ms: u64, i: Input) -> (Outcome, Vec<Effect>) { c.apply_at(i, Millis(ms), b) }
fn act_at(c: &mut Core, b: &Fake, ms: u64, a: Action) -> (Outcome, Vec<Effect>) { at(c, b, ms, Input::Action { action: a, source: UI }) }
fn direct(c: &mut Core, b: &Fake, ms: u64, p: Passage) -> Outcome { let s = c.session; at(c, b, ms, Input::DirectCard { card: card(p, 950), session: s }).0 }
fn paras(c: &mut Core, b: &Fake, ms: u64, ps: &[Passage]) { let s = c.session; at(c, b, ms, Input::Paraphrases { batch: ps.iter().map(|p| card(*p, 600)).collect(), session: s }); }

#[test]
fn direct_cards_are_newest_first_deduped_capped_and_need_verified_text() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    assert_eq!(direct(&mut c, &b, 0, j(3, 16)), Outcome::Applied);
    direct(&mut c, &b, 10, j(4, 1));
    direct(&mut c, &b, 20, j(3, 16));
    let order: Vec<_> = c.feeds.direct.iter().map(|d| d.passage).collect();
    assert_eq!(order, vec![j(3, 16), j(4, 1)], "a repeat moves to the top, no duplicate");
    assert_eq!(direct(&mut c, &b, 30, j(4, 60)), Outcome::NoOp("no verified text"));
    for v in 1..=30 { direct(&mut c, &b, 40 + v as u64, j(21, v.min(25))); }
    assert!(c.feeds.direct.len() <= 25);
    let old = c.session;
    act(&mut c, &b, Action::LiveSet(false));
    assert_eq!(c.apply(Input::DirectCard { card: card(j(3, 1), 900), session: SessionRev(old.0 + 7) }, &b).0, Outcome::NoOp("stale session"));
}

#[test]
fn number_keys_present_the_nth_card_and_mark_it_presented() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 16));
    direct(&mut c, &b, 1, j(4, 1));
    assert_eq!(act(&mut c, &b, Action::PresentDetection(2)).0, Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    assert!(c.feeds.direct.iter().find(|d| d.passage == j(3, 16)).unwrap().presented);
    assert_eq!(act(&mut c, &b, Action::PresentDetection(9)).0, Outcome::NoOp("no such item"));
    assert_eq!(act(&mut c, &b, Action::PresentDetection(0)).0, Outcome::NoOp("no such item"));
    // A presented card survives a withdraw; an unpresented one does not.
    let s = c.session;
    c.apply(Input::DirectWithdrawn { passage: j(3, 16), session: s }, &b);
    c.apply(Input::DirectWithdrawn { passage: j(4, 1), session: s }, &b);
    assert_eq!(c.feeds.direct.iter().map(|d| d.passage).collect::<Vec<_>>(), vec![j(3, 16)]);
}

#[test]
fn dismiss_suppresses_the_same_reference_for_ten_seconds() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 16));
    let id = c.feeds.direct[0].id;
    assert_eq!(act_at(&mut c, &b, 100, Action::DetectionsDismiss(id)).0, Outcome::Applied);
    assert_eq!(direct(&mut c, &b, 5_000, j(3, 16)), Outcome::NoOp("dismissed recently"));
    assert_eq!(direct(&mut c, &b, 10_100, j(3, 16)), Outcome::Applied);
}

#[test]
fn clear_can_be_undone_for_eight_seconds() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 16));
    paras(&mut c, &b, 0, &[j(4, 1)]);
    assert_eq!(act_at(&mut c, &b, 1_000, Action::DetectionsClear(None)).0, Outcome::Applied);
    assert!(c.feeds.direct.is_empty() && c.feeds.paraphrases.is_empty());
    direct(&mut c, &b, 2_000, j(21, 1));
    assert_eq!(act_at(&mut c, &b, 3_000, Action::DetectionsUndoClear(None)).0, Outcome::Applied);
    assert_eq!(c.feeds.direct.iter().map(|d| d.passage).collect::<Vec<_>>(), vec![j(21, 1), j(3, 16)]);
    act_at(&mut c, &b, 4_000, Action::DetectionsClear(None));
    assert_eq!(act_at(&mut c, &b, 12_001, Action::DetectionsUndoClear(None)).0, Outcome::NoOp("nothing to restore"));
}

#[test]
fn frozen_paraphrases_hold_updates_until_applied_and_expire_after_retention() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    paras(&mut c, &b, 0, &[j(3, 16), j(3, 17)]);
    act_at(&mut c, &b, 10, Action::ParaphrasesFreeze(true));
    paras(&mut c, &b, 20, &[j(4, 1), j(3, 16)]);
    assert_eq!(c.feeds.paraphrases.len(), 2, "nothing added while frozen");
    assert_eq!(c.feeds.pending_count(), 1);
    // Retention does not run while frozen.
    act_at(&mut c, &b, 70_000, Action::AutoSet(false));
    assert_eq!(c.feeds.paraphrases.len(), 2);
    assert_eq!(act_at(&mut c, &b, 70_001, Action::SuggestionsApply).0, Outcome::Applied);
    assert_eq!(c.feeds.paraphrases[0].passage, j(4, 1), "new cards enter at the top");
    // Unfreeze: retention runs again; 3:17 was last heard at 0 and is gone.
    act_at(&mut c, &b, 70_002, Action::ParaphrasesFreeze(false));
    assert!(!c.feeds.paraphrases.iter().any(|p| p.passage == j(3, 17)));
    assert!(c.feeds.paraphrases.iter().any(|p| p.passage == j(4, 1)));
}

#[test]
fn paraphrases_never_present_automatically() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::AutoSet(true));
    paras(&mut c, &b, 0, &[j(3, 16)]);
    assert_eq!(c.live_passage(), None);
}

#[test]
fn queue_add_passage_records_origin_and_time_and_never_presents() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let (o, fx) = act_at(&mut c, &b, 5, Action::QueueAddPassage(j(3, 16), QueueOrigin::Paraphrase));
    assert_eq!(o, Outcome::Applied);
    assert!(fx.is_empty());
    assert_eq!(c.preview, None, "Preview is not touched");
    assert_eq!((c.queue[0].origin, c.queue[0].added_at), (QueueOrigin::Paraphrase, Millis(5)));
    assert_eq!(act(&mut c, &b, Action::QueueAddPassage(j(3, 16), QueueOrigin::Manual)).0, Outcome::NoOp("already in the queue"));
    let id = c.queue[0].id;
    assert_eq!(act(&mut c, &b, Action::PresentItem(ItemRef::Queue(id))).0, Outcome::Applied);
    assert_eq!(c.queue_active, Some(id));
}

#[test]
fn transcript_accepts_only_the_current_run_and_journals_each_final_once() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let seg = |u: u64, t: &str| Segment { utterance: u, text: t.into(), start_ms: 0, end_ms: 1, replayed: false };
    let s = c.session;
    assert_eq!(c.apply(Input::Transcript { segment: seg(1, "a"), is_final: true, session: s, run: RunId(1) }, &b).0, Outcome::NoOp("stale run"));
    c.apply(Input::RunStarted(RunId(1)), &b);
    c.apply(Input::Transcript { segment: seg(1, "John three"), is_final: false, session: s, run: RunId(1) }, &b);
    assert!(c.feeds.transcript.partial.is_some());
    let (_, fx) = c.apply(Input::Transcript { segment: seg(1, "John three sixteen"), is_final: true, session: s, run: RunId(1) }, &b);
    assert!(matches!(&fx[..], [Effect::Journal { .. }]));
    assert!(c.feeds.transcript.partial.is_none());
    let (_, fx) = c.apply(Input::Transcript { segment: seg(1, "again"), is_final: true, session: s, run: RunId(1) }, &b);
    assert!(fx.is_empty(), "a re-delivered final is ignored");
    c.apply(Input::RunStarted(RunId(2)), &b);
    assert_eq!(c.apply(Input::Transcript { segment: seg(2, "old"), is_final: true, session: s, run: RunId(1) }, &b).0, Outcome::NoOp("stale run"));
}

#[test]
fn fade_theme_threshold_and_listen_emit_effects_with_clamping() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    assert_eq!(act(&mut c, &b, Action::OutputFade(1500)).0, Outcome::NoOp("already set"));
    assert_eq!(act(&mut c, &b, Action::OutputFade(400)).1, vec![Effect::Fade(400)]);
    assert!(matches!(act(&mut c, &b, Action::ThemeSet("classic".into())).0, Outcome::Rejected(_)));
    c.apply(Input::ThemesAvailable(vec!["Classic Dark".into()]), &b);
    assert_eq!(act(&mut c, &b, Action::ThemeSet(" classic dark ".into())).1, vec![Effect::MainTheme("Classic Dark".into())]);
    assert_eq!(act(&mut c, &b, Action::DetectThreshold(100)).1, vec![Effect::DetectThreshold(500)]);
    assert_eq!(act(&mut c, &b, Action::DetectThreshold(2000)).1, vec![Effect::DetectThreshold(1000)]);
    c.apply(Input::ListenBlocked(Some("Add a Deepgram key in Settings".into())), &b);
    assert!(matches!(act(&mut c, &b, Action::ListenToggle).0, Outcome::Rejected(_)));
    c.apply(Input::ListenBlocked(None), &b);
    assert_eq!(act(&mut c, &b, Action::ListenToggle).1, vec![Effect::Listen(true)]);
}

#[test]
fn new_session_requires_stopped_and_off_air_then_resets_feeds() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 16));
    c.apply(Input::RunStarted(RunId(1)), &b);
    assert!(matches!(act(&mut c, &b, Action::SessionNew).0, Outcome::Rejected(_)));
    c.apply(Input::RunEnded(RunId(1)), &b);
    let (o, fx) = act(&mut c, &b, Action::SessionNew);
    assert_eq!(o, Outcome::Applied);
    assert_eq!(fx, vec![Effect::SessionReset(SessionRev(1))]);
    assert!(c.feeds.direct.is_empty());
}

#[test]
fn new_session_clears_the_queue_preview_and_live_verse() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::QueueAdd);
    act(&mut c, &b, Action::AutoSet(true));
    let (o, fx) = act(&mut c, &b, Action::SessionNew);
    assert_eq!(o, Outcome::Applied);
    assert!(matches!(&fx[..], [Effect::Render(p), Effect::SessionReset(_)] if !p.on_air));
    assert!(c.queue.is_empty() && c.preview.is_none() && c.live_passage().is_none());
    assert!(c.auto, "Auto is a setting, not part of the session");
}

#[test]
fn a_restored_session_never_reaches_live() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let seg = |n: u64| Segment { utterance: u64::MAX - n, text: format!("line {n}").into(), start_ms: 0, end_ms: 0, replayed: false };
    let saved = SavedSession {
        transcript: vec![seg(1), seg(0)],
        queue: vec![(j(3, 16), QueueOrigin::Direct, Millis(5)), (j(3, 17), QueueOrigin::Manual, Millis(9))],
        direct: vec![SavedCard { card: card(j(3, 16), 950), first_at: Millis(1), last_at: Millis(2) }],
        paraphrases: Vec::new(),
    };
    let live = c.live.clone();
    c.apply(Input::PreferencesLoaded(Preferences { auto: Some(true), ..Preferences::default() }), &b);
    let (o, fx) = c.apply(Input::SessionRestored(Box::new(saved)), &b);
    assert_eq!((o, fx), (Outcome::Applied, vec![]));
    assert_eq!((c.live.clone(), c.on_air), (live, false));
    assert_eq!(c.queue.iter().map(|q| q.passage).collect::<Vec<_>>(), [j(3, 16), j(3, 17)]);
    assert_eq!(c.feeds.transcript.finals.iter().map(|s| &*s.text).collect::<Vec<_>>(), ["line 1", "line 0"]);
    assert_eq!(c.feeds.direct.len(), 1);
}

#[test]
fn preferences_ignore_translations_that_are_gone() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let gone = TranslationCode::new("GONE").unwrap();
    let p = Preferences {
        primary: Some(gone.clone()),
        secondary: Some(Some(gone)),
        detect_threshold: Some(100),
        main_theme: Some("Vespers".into()),
        ..Preferences::default()
    };
    let (_, fx) = c.apply(Input::PreferencesLoaded(p), &b);
    assert_eq!((c.primary.clone(), c.secondary.clone(), c.follow), (kjv(), None, false));
    assert_eq!(fx, vec![Effect::DetectThreshold(500), Effect::MainTheme("Vespers".into())]);
}

#[test]
fn go_live_question_uses_operator_wording() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    assert_eq!(act(&mut c, &b, Action::LiveToggle).0, Outcome::NeedsConfirm(CONFIRM_GO_LIVE));
}

#[test]
fn paraphrase_cards_keep_their_place_when_new_batches_arrive() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    paras(&mut c, &b, 0, &[j(3, 16), j(3, 17), j(3, 18)]);
    let before: Vec<_> = c.feeds.paraphrases.iter().map(|p| (p.id, p.passage)).collect();
    // A later batch ranks them in the opposite order and adds one: nothing already shown moves.
    paras(&mut c, &b, 1_000, &[j(3, 18), j(4, 1), j(3, 16)]);
    let after: Vec<_> = c.feeds.paraphrases.iter().map(|p| (p.id, p.passage)).collect();
    assert_eq!(after[0].1, j(4, 1));
    assert_eq!(&after[1..], &before[..]);
}

// ---- review findings ----

const VOICE: Source = Source::Automatic(AutoKind::Voice);
fn auto_act(c: &mut Core, b: &Fake, a: Action) -> Outcome { c.apply(Input::Action { action: a, source: VOICE }, b).0 }

#[test]
fn automatic_actions_need_auto_or_follow_and_never_touch_operator_controls() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    for a in [Action::VerseNext, Action::PresentPassage(j(4, 1)), Action::PreviewSet(j(4, 1))] {
        assert_eq!(auto_act(&mut c, &b, a), Outcome::NoOp("automatic input is off for this"));
    }
    for a in [Action::Clear, Action::Black, Action::LiveToggle, Action::AutoSet(true), Action::QueueClear, Action::SessionNew] {
        assert_eq!(auto_act(&mut c, &b, a), Outcome::NoOp("automatic input is off for this"));
    }
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    act(&mut c, &b, Action::AutoSet(true));
    assert_eq!(auto_act(&mut c, &b, Action::VerseNext), Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 17)));
}

#[test]
fn follow_does_not_move_a_preview_the_operator_chose_later() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::FollowSet(true));
    let seen = c.seen();
    act(&mut c, &b, Action::PreviewSet(j(4, 7)));
    detect(&mut c, &b, j(3, 16), seen);
    assert_eq!(c.preview, Some(j(4, 7)));
    detect_now(&mut c, &b, j(3, 16));
    assert_eq!(c.preview, Some(j(3, 16)));
}

#[test]
fn rearming_auto_waits_for_a_new_candidate() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::AutoSet(true));
    let seen = c.seen();
    act(&mut c, &b, Action::AutoSet(false));
    act(&mut c, &b, Action::AutoSet(true));
    assert_eq!(detect(&mut c, &b, j(3, 16), seen), Outcome::NoOp("Auto changed since"));
    assert_eq!(c.live_passage(), None);
}

#[test]
fn removing_the_active_row_keeps_the_place_in_the_queue() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    for v in [1, 2, 3] { act(&mut c, &b, Action::QueueAddPassage(j(3, v), QueueOrigin::Manual)); }
    act(&mut c, &b, Action::QueueNext);
    act(&mut c, &b, Action::QueueNext);
    let active = c.queue_active.unwrap();
    act(&mut c, &b, Action::QueueRemove(active));
    act(&mut c, &b, Action::QueueNext);
    assert_eq!(c.live_passage(), Some(j(3, 3)), "3:2 removed, next is 3:3 not 3:1");
    // Removing the first active row: next is the new first row.
    let mut c = Core::new(kjv());
    for v in [1, 2] { act(&mut c, &b, Action::QueueAddPassage(j(3, v), QueueOrigin::Manual)); }
    act(&mut c, &b, Action::QueueNext);
    let first = c.queue_active.unwrap();
    act(&mut c, &b, Action::QueueRemove(first));
    act(&mut c, &b, Action::QueueNext);
    assert_eq!(c.live_passage(), Some(j(3, 2)));
}

#[test]
fn going_off_air_before_any_present_still_seeds_from_preview() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::LiveSet(true));
    act(&mut c, &b, Action::LiveSet(false));
    act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    act(&mut c, &b, Action::LiveSet(true));
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn hiding_the_screen_blocks_a_stale_detection() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::AutoSet(true));
    detect_now(&mut c, &b, j(3, 1));
    act(&mut c, &b, Action::LiveSet(true));
    let seen = c.seen();
    act(&mut c, &b, Action::LiveSet(false));
    assert_eq!(detect(&mut c, &b, j(3, 16), seen), Outcome::NoOp("operator acted since"));
}

#[test]
fn confirming_go_live_never_turns_the_screen_off() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    assert!(matches!(act(&mut c, &b, Action::LiveToggle).0, Outcome::NeedsConfirm(_)));
    c.apply(Input::OutputsAvailable(true), &b);
    act(&mut c, &b, Action::LiveSet(true));
    c.apply(Input::Confirmed(Action::LiveToggle), &b);
    assert!(c.on_air);
}

#[test]
fn translation_change_without_the_verse_keeps_text_bumps_rev_and_tells_the_operator() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    let rev = c.live.rev;
    let (_, fx) = act(&mut c, &b, Action::TranslationSet(TranslationCode::new("YOR").unwrap()));
    assert!(fx.iter().any(|e| matches!(e, Effect::Notice(_))));
    assert!(c.live.rev > rev);
    match &c.live.content { LiveContent::Scripture { primary, .. } => assert_eq!(primary.as_str(), "KJV"), _ => panic!() }
}

#[test]
fn ranges_skip_omitted_verses_and_stepping_follows_the_primary() {
    let (b, mut c) = (Fake::new(), Core::new(TranslationCode::new("YOR").unwrap()));
    // YOR lacks 3:17.
    let range = Passage::range(PassageRef::new(43, 3, 16).unwrap(), 18).unwrap();
    assert_eq!(act(&mut c, &b, Action::PresentPassage(range)).0, Outcome::Applied);
    match &c.live.content { LiveContent::Scripture { verses, .. } => assert_eq!(verses.len(), 2), _ => panic!() }
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    act(&mut c, &b, Action::VerseNext);
    assert_eq!(c.live_passage(), Some(j(3, 18)));
    act(&mut c, &b, Action::VersePrev);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    // Ends must exist; malformed passages never resolve or panic.
    let bad_end = Passage::range(PassageRef::new(43, 3, 16).unwrap(), 17).unwrap();
    assert!(matches!(act(&mut c, &b, Action::PresentPassage(bad_end)).0, Outcome::Rejected(_)));
    let upside_down = Passage { book: 43, chapter: 3, start: 9, end: 2 };
    assert!(matches!(act(&mut c, &b, Action::PresentPassage(upside_down)).0, Outcome::Rejected(_)));
    let zero = Passage { book: 43, chapter: 0, start: 1, end: 1 };
    assert!(matches!(act(&mut c, &b, Action::PresentPassage(zero)).0, Outcome::Rejected(_)));
}

#[test]
fn operator_present_also_stages_preview() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.apply(Input::Action { action: Action::PresentPassage(j(3, 16)), source: Source::Operator(OperatorVia::Remote) }, &b);
    assert_eq!(c.preview, Some(j(3, 16)));
}

#[test]
fn one_section_clears_and_comes_back_without_the_other() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let (d, p) = (Some(CardKind::Direct), Some(CardKind::Paraphrase));
    direct(&mut c, &b, 0, j(3, 16));
    paras(&mut c, &b, 0, &[j(3, 17), j(3, 18)]);
    act_at(&mut c, &b, 100, Action::ParaphrasesFreeze(true));
    paras(&mut c, &b, 200, &[j(4, 1)]);
    let cards = c.feeds.paraphrases.clone();

    assert_eq!(act_at(&mut c, &b, 1_000, Action::DetectionsClear(p)).0, Outcome::Applied);
    assert!(c.feeds.paraphrases.is_empty() && c.feeds.pending_count() == 0);
    assert_eq!(c.feeds.direct.len(), 1, "Direct references are untouched");
    assert_eq!(act_at(&mut c, &b, 1_001, Action::DetectionsClear(p)).0, Outcome::NoOp("lists are empty"));

    // Clearing the other section later does not lose this section's undo.
    act_at(&mut c, &b, 3_000, Action::DetectionsClear(d));
    assert_eq!(act_at(&mut c, &b, 4_000, Action::DetectionsUndoClear(p)).0, Outcome::Applied);
    assert_eq!(c.feeds.paraphrases, cards);
    assert_eq!(c.feeds.pending_count(), 1, "waiting updates come back too");
    assert!(c.feeds.direct.is_empty() && c.feeds.can_undo_clear(CardKind::Direct, Millis(4_000)));
    assert_eq!(act_at(&mut c, &b, 11_000, Action::DetectionsUndoClear(d)).0, Outcome::NoOp("nothing to restore"));
}

#[test]
fn a_card_arriving_just_before_the_number_key_does_not_change_what_goes_on_air() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 16));
    direct(&mut c, &b, 10_000, j(4, 1));
    direct(&mut c, &b, 10_300, j(4, 2));
    // Both arrivals are too fresh to have been read: 1 still means John 3:16.
    act_at(&mut c, &b, 10_500, Action::PresentDetection(1));
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    // The first arrival has been on screen long enough, the second has not.
    act_at(&mut c, &b, 10_800, Action::PresentDetection(1));
    assert_eq!(c.live_passage(), Some(j(4, 1)));
    act_at(&mut c, &b, 11_000, Action::PresentDetection(1));
    assert_eq!(c.live_passage(), Some(j(4, 2)));
    // Only the new list has a fourth card, so 4 can only mean that one.
    direct(&mut c, &b, 20_000, j(4, 3));
    act_at(&mut c, &b, 20_100, Action::PresentDetection(4));
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn a_paraphrase_timing_out_just_before_its_number_is_pressed_still_goes_on_air() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    paras(&mut c, &b, 0, &[j(3, 16), j(3, 17)]);
    // The second is heard again, so only the first times out, and the second takes its place.
    paras(&mut c, &b, 3_000, &[j(3, 17)]);
    c.apply_at(Input::Tick, Millis(5_000), &b);
    assert_eq!(c.feeds.paraphrases.iter().map(|p| p.passage).collect::<Vec<_>>(), [j(3, 17)]);
    act_at(&mut c, &b, 5_300, Action::PresentParaphrase(1));
    assert_eq!(c.live_passage(), Some(j(3, 16)), "what 1 meant when the key was pressed");
    act_at(&mut c, &b, 5_800, Action::PresentParaphrase(1));
    assert_eq!(c.live_passage(), Some(j(3, 17)));
}

#[test]
fn number_keys_follow_the_operators_own_changes_at_once() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    c.feeds.limits.retain_ms = 60_000;
    paras(&mut c, &b, 0, &[j(3, 16), j(3, 17)]);
    let first = c.feeds.paraphrases[0].id;
    act_at(&mut c, &b, 5_000, Action::DetectionsDismiss(first));
    act_at(&mut c, &b, 5_100, Action::PresentParaphrase(1));
    assert_eq!(c.live_passage(), Some(j(3, 17)));
    // Updates released by the freeze ending are not the operator's change.
    act_at(&mut c, &b, 6_000, Action::ParaphrasesFreeze(true));
    paras(&mut c, &b, 6_100, &[j(4, 1)]);
    act_at(&mut c, &b, 9_000, Action::ParaphrasesFreeze(false));
    act_at(&mut c, &b, 9_100, Action::PresentParaphrase(1));
    assert_eq!(c.live_passage(), Some(j(3, 17)));
}

#[test]
fn time_alone_expires_paraphrases() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    paras(&mut c, &b, 0, &[j(3, 16)]);
    c.apply_at(Input::Tick, Millis(4_999), &b);
    assert_eq!(c.feeds.paraphrases.len(), 1);
    c.apply_at(Input::Tick, Millis(5_000), &b);
    assert!(c.feeds.paraphrases.is_empty());
}

fn listed(c: &Core) -> Vec<Passage> { c.feeds.direct.iter().map(|d| d.passage).collect() }
fn withdrawn(c: &mut Core, b: &Fake, p: Passage) -> Outcome { let s = c.session; c.apply(Input::DirectWithdrawn { passage: p, session: s }, b).0 }

#[test]
fn a_held_direct_list_does_not_change_until_it_is_released() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 16));
    direct(&mut c, &b, 1, j(4, 1));
    act(&mut c, &b, Action::DirectFreeze(true));
    let before = c.feeds.direct.clone();
    direct(&mut c, &b, 10, j(21, 1));
    direct(&mut c, &b, 11, j(3, 16));
    direct(&mut c, &b, 12, j(21, 2));
    assert_eq!(c.feeds.direct, before, "nothing added, moved or refreshed");
    assert_eq!(c.feeds.direct_pending_count(), 2, "3:16 is already listed");
    assert_eq!(act(&mut c, &b, Action::DirectApply).0, Outcome::Applied);
    assert_eq!(listed(&c), [j(21, 2), j(3, 16), j(21, 1), j(4, 1)], "as if it had never been held");
    assert_eq!(c.feeds.direct[1].id, before[1].id, "a repeat is still the same card");
    assert_eq!(c.feeds.direct[0].first_at, Millis(12), "when it was heard, not when it was shown");
    assert_eq!(act(&mut c, &b, Action::DirectApply).0, Outcome::NoOp("no updates"));
    direct(&mut c, &b, 20, j(4, 2));
    act(&mut c, &b, Action::DirectFreeze(false));
    assert_eq!(listed(&c)[0], j(4, 2), "leaving applies the rest");
}

#[test]
fn a_card_withdrawn_while_held_goes_when_released() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    direct(&mut c, &b, 0, j(3, 1));
    direct(&mut c, &b, 1, j(4, 1));
    act(&mut c, &b, Action::DirectFreeze(true));
    withdrawn(&mut c, &b, j(4, 1));
    assert_eq!(listed(&c), [j(4, 1), j(3, 1)], "still in place under the pointer");
    direct(&mut c, &b, 2, j(21, 1));
    withdrawn(&mut c, &b, j(21, 1));
    assert_eq!(c.feeds.direct_pending_count(), 0);
    act(&mut c, &b, Action::DirectFreeze(false));
    assert_eq!(listed(&c), [j(3, 1)]);
    // Withdrawn, then really cited: it stays.
    act(&mut c, &b, Action::DirectFreeze(true));
    withdrawn(&mut c, &b, j(3, 1));
    direct(&mut c, &b, 3, j(3, 1));
    act(&mut c, &b, Action::DirectFreeze(false));
    assert_eq!(listed(&c), [j(3, 1)]);
}

#[test]
fn auto_presents_while_the_direct_list_is_held() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::AutoSet(true));
    direct(&mut c, &b, 0, j(3, 1));
    act(&mut c, &b, Action::DirectFreeze(true));
    let (session, seen) = (c.session, c.seen());
    direct(&mut c, &b, 1, j(3, 16));
    c.apply(Input::Detected { passage: j(3, 16), kind: AutoKind::Detection, session, seen }, &b);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    assert_eq!(listed(&c), [j(3, 1)]);
    // It was on screen, so its final cannot take it out of the list.
    withdrawn(&mut c, &b, j(3, 16));
    act(&mut c, &b, Action::DirectFreeze(false));
    assert_eq!(listed(&c), [j(3, 16), j(3, 1)]);
    assert!(c.feeds.direct[0].presented);
}

#[test]
fn an_empty_list_is_never_held_and_clear_takes_what_was_waiting() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::DirectFreeze(true));
    act(&mut c, &b, Action::ParaphrasesFreeze(true));
    direct(&mut c, &b, 0, j(3, 1));
    paras(&mut c, &b, 0, &[j(4, 1)]);
    assert_eq!((c.feeds.direct.len(), c.feeds.paraphrases.len()), (1, 1));
    direct(&mut c, &b, 1, j(3, 2));
    act(&mut c, &b, Action::DetectionsClear(Some(CardKind::Direct)));
    assert_eq!((c.feeds.direct.len(), c.feeds.direct_pending_count()), (0, 0));
    act(&mut c, &b, Action::DetectionsUndoClear(Some(CardKind::Direct)));
    assert_eq!(listed(&c), [j(3, 2), j(3, 1)]);
    // Dismissing a listed card also drops its waiting repeat.
    direct(&mut c, &b, 2, j(3, 1));
    let id = c.feeds.direct[1].id;
    act(&mut c, &b, Action::DetectionsDismiss(id));
    act(&mut c, &b, Action::DirectFreeze(false));
    assert_eq!(listed(&c), [j(3, 2)]);
}

#[test]
fn a_failed_start_and_a_quick_restart_leave_listening_right() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    act(&mut c, &b, Action::ListenToggle);
    assert_eq!(c.apply(Input::StartFailed, &b).0, Outcome::Applied);
    assert!(!c.listening);
    act(&mut c, &b, Action::ListenToggle);
    c.apply(Input::RunStarted(RunId(1)), &b);
    act(&mut c, &b, Action::ListenToggle);
    assert!(!c.listening && c.run.is_some(), "the last words are still coming in");
    act(&mut c, &b, Action::ListenToggle);
    c.apply(Input::RunEnded(RunId(1)), &b);
    assert!(c.listening, "the old run ending does not cancel the new start");
    c.apply(Input::RunStarted(RunId(2)), &b);
    c.apply(Input::RunEnded(RunId(2)), &b);
    assert!(!c.listening, "a run that ends by itself does");
}

/// One output for the Bible alone, one for songs alone, and whether one shows both.
fn two_outputs(c: &mut Core, b: &Fake, both: bool) {
    c.apply(Input::OutputsShow(OutputsShow { bible_alone: true, songs_alone: true, both }), b);
    let cue = |n: u16| SongCue {
        key: CueKey(format!("s{n}").into()),
        item: 0,
        chip: n,
        title: "Song".into(),
        group: "Verse".into(),
        words: "La la".into(),
        caption: None,
        number: n,
        total: 2,
        sung: true,
    };
    c.apply(Input::SongRun { run: [cue(1), cue(2)].into(), preview: None }, b);
}
fn sing(c: &mut Core, b: &Fake, n: u16) {
    assert_eq!(act(c, b, Action::SongPresent(CueKey(format!("s{n}").into()))).0, Outcome::Applied);
}
fn slide(c: &Core) -> Option<u16> {
    c.live_song().map(|s| s.number)
}

#[test]
fn a_verse_and_a_song_stay_up_on_outputs_of_their_own() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    two_outputs(&mut c, &b, false);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    sing(&mut c, &b, 1);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 16)), Some(1)));
    act(&mut c, &b, Action::VerseNext);
    act(&mut c, &b, Action::SongNext);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 17)), Some(2)));
    // Auto may show a verse: it is not in the way of the song.
    act(&mut c, &b, Action::AutoSet(true));
    assert_eq!(detect_now(&mut c, &b, j(3, 18)), Outcome::Applied);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 18)), Some(2)));
    let p = c.program();
    assert!(p.live_of(p.desk_for(true, false)).is_verse());
    assert!(p.live_of(p.desk_for(false, true)).is_song());
}

#[test]
fn clear_is_for_the_page_in_front_while_outputs_are_apart() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    two_outputs(&mut c, &b, false);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    assert!(!c.shows_cleared());
    sing(&mut c, &b, 1);
    act(&mut c, &b, Action::Clear);
    assert_eq!((c.live_passage(), slide(&c)), (None, Some(1)));
    assert!(c.shows_cleared() && c.can_restore());
    assert!(matches!(act(&mut c, &b, Action::Clear).0, Outcome::NoOp(_)), "the song is left alone");
    c.apply(Input::DeskShown(Desk::Songs), &b);
    assert!(!c.shows_cleared());
    act(&mut c, &b, Action::Clear);
    assert_eq!(slide(&c), None);
    act(&mut c, &b, Action::Restore);
    assert_eq!((c.live_passage(), slide(&c)), (None, Some(1)));
    c.apply(Input::DeskShown(Desk::Bible), &b);
    act(&mut c, &b, Action::Restore);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 16)), Some(1)));
    // A remote control is on no page: it clears everything, and brings it all back.
    let remote = |c: &mut Core, action| c.apply(Input::Action { action, source: Source::Operator(OperatorVia::Remote) }, &b).0;
    remote(&mut c, Action::Clear);
    assert_eq!((c.live_passage(), slide(&c)), (None, None));
    remote(&mut c, Action::Restore);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 16)), Some(1)));
}

#[test]
fn an_output_for_both_shows_the_newest_and_the_rest_keep_theirs() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    two_outputs(&mut c, &b, true);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    sing(&mut c, &b, 1);
    assert!(c.live_on(true, true).is_song());
    assert!(c.live_on(true, false).is_verse());
    // Auto changes the verse where only verses go, and leaves the song on the shared output.
    act(&mut c, &b, Action::AutoSet(true));
    assert_eq!(detect_now(&mut c, &b, j(3, 18)), Outcome::Applied);
    assert_eq!(c.live_passage(), Some(j(3, 18)));
    assert!(c.live_on(true, true).is_song());
    // Following the singing does not take the shared output back from a verse put up since.
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    act(&mut c, &b, Action::SongFollowSet(true));
    let seen = c.song().map(|l| l.rev).unwrap();
    assert_eq!(c.apply(Input::SongHeard { slide: CueKey("s2".into()), seen }, &b).0, Outcome::Applied);
    assert!(c.live_on(true, true).is_verse());
    assert_eq!(slide(&c), Some(2));
    // Clear is for the page in front here too. The shared output does not go back to the song.
    act(&mut c, &b, Action::Clear);
    assert_eq!((c.live_passage(), slide(&c)), (None, Some(2)));
    assert!(c.live_on(true, true).is_cleared());
    act(&mut c, &b, Action::Restore);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 17)), Some(2)));
    assert!(c.live_on(true, true).is_verse());
}

#[test]
fn without_an_output_of_its_own_a_verse_goes_when_a_song_comes() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    two_outputs(&mut c, &b, false);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    sing(&mut c, &b, 1);
    c.apply(Input::OutputsShow(OutputsShow::default()), &b);
    assert_eq!((c.live_passage(), slide(&c)), (None, Some(1)));
    act(&mut c, &b, Action::PresentPassage(j(3, 17)));
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 17)), None));
}

#[test]
fn a_long_verse_steps_through_its_parts_beside_a_song() {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    two_outputs(&mut c, &b, false);
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    sing(&mut c, &b, 1);
    let rev = c.verse_rev();
    c.apply(Input::LivePages { rev, count: 2 }, &b);
    act(&mut c, &b, Action::VerseNext);
    assert_eq!((c.live_passage(), c.live_page()), (Some(j(3, 16)), (1, 2)));
    sing(&mut c, &b, 2);
    assert_eq!(c.live_page(), (1, 2), "a new slide leaves the verse where it is");
    act(&mut c, &b, Action::VerseNext);
    assert_eq!((c.live_passage(), slide(&c)), (Some(j(3, 17)), Some(2)));
}
