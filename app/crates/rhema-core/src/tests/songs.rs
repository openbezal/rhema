//! Song slides share Live with the Bible (SONG-08 – SONG-14, SONG-74, SONG-101).

use super::*;

fn cue(item: u32, chip: u16, n: u16, group: &str, words: &str) -> SongCue {
    SongCue { key: k(item, n), item, chip, title: format!("Song {item}").into(), group: group.into(), words: words.into(), caption: None, number: n, total: 4, sung: !words.is_empty() }
}
fn k(item: u32, n: u16) -> CueKey { CueKey(format!("{item}/{n}").into()) }

/// Two songs of verse (two slides), chorus and Blank, opened on the Songs desk.
fn desk() -> (Fake, Core) {
    let (b, mut c) = (Fake::new(), Core::new(kjv()));
    let run: Vec<SongCue> = (0..2)
        .flat_map(|s| [cue(s, 1, 1, "Verse 1", "a\nb"), cue(s, 1, 2, "Verse 1", "c"), cue(s, 2, 3, "Chorus", "d"), cue(s, 3, 4, "Blank", "")])
        .collect();
    c.apply(Input::DeskShown(Desk::Songs), &b);
    let (_, fx) = c.apply(Input::SongRun { run: run.into(), preview: None }, &b);
    assert!(fx.is_empty(), "opening a song never touches a screen");
    c.on_air = true;
    (b, c)
}
fn live(c: &Core) -> Option<CueKey> { c.live_song().map(|s| s.key.clone()) }
fn heard(c: &mut Core, b: &Fake) -> Outcome {
    let (session, seen) = (c.session, c.seen());
    c.apply(Input::Detected { passage: j(3, 16), kind: AutoKind::Detection, session, seen }, b).0
}

#[test]
fn next_walks_through_blank_into_the_next_song_and_stops_at_the_end() {
    let (b, mut c) = desk();
    for want in [k(0, 1), k(0, 2), k(0, 3), k(0, 4), k(1, 1), k(1, 2), k(1, 3), k(1, 4)] {
        let (o, fx) = act(&mut c, &b, Action::SongNext);
        assert_eq!((o, fx.len(), live(&c)), (Outcome::Applied, 1, Some(want.clone())));
        assert_eq!(c.songs.preview, Some(want), "what is shown is also in Preview");
    }
    assert_eq!(act(&mut c, &b, Action::SongNext), (Outcome::NoOp("End of playlist"), vec![]));
    act(&mut c, &b, Action::SongPrevItem);
    assert_eq!(live(&c), Some(k(0, 1)));
    assert_eq!(act(&mut c, &b, Action::SongPrev).0, Outcome::NoOp("Start of playlist"));
    act(&mut c, &b, Action::SongNextItem);
    assert_eq!(live(&c), Some(k(1, 1)));
    act(&mut c, &b, Action::SongJump(2));
    assert_eq!(live(&c), Some(k(1, 3)));
    assert_eq!(act(&mut c, &b, Action::SongJump(9)).0, Outcome::NoOp("no such part"));
}

#[test]
fn preview_and_a_new_running_order_never_change_the_screen() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::SongPresent(k(0, 2)));
    let before = c.live.clone();
    assert_eq!(act(&mut c, &b, Action::SongPreview(k(1, 3))), (Outcome::Applied, vec![]));
    let edited: Vec<SongCue> = vec![cue(0, 1, 1, "Verse 1", "new"), cue(0, 1, 2, "Verse 1", "new words")];
    let (_, fx) = c.apply(Input::SongRun { run: edited.into(), preview: None }, &b);
    assert_eq!((&c.live, fx), (&before, vec![]));
    assert_eq!(c.songs.preview, Some(k(0, 1)), "its slide is gone");
    act(&mut c, &b, Action::SongPrev);
    assert_eq!(&*c.live_song().unwrap().words, "new");
}

#[test]
fn clear_keeps_the_place_and_can_be_undone() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::SongPresent(k(0, 2)));
    act(&mut c, &b, Action::Clear);
    assert!(live(&c).is_none());
    act(&mut c, &b, Action::Restore);
    assert_eq!(live(&c), Some(k(0, 2)));
    act(&mut c, &b, Action::Clear);
    act(&mut c, &b, Action::SongPreview(k(1, 1)));
    act(&mut c, &b, Action::SongNext);
    assert_eq!(live(&c), Some(k(0, 3)));
    act(&mut c, &b, Action::Black);
    act(&mut c, &b, Action::SongNext);
    assert_eq!((c.black, live(&c)), (false, Some(k(0, 4))));
}

#[test]
fn a_verse_heard_during_a_song_never_replaces_it() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::AutoSet(true));
    act(&mut c, &b, Action::SongNext);
    assert_eq!(heard(&mut c, &b), Outcome::NoOp("a song is on screen"));
    let auto = Source::Automatic(AutoKind::Voice);
    assert_eq!(c.apply(Input::Action { action: Action::PresentPassage(j(3, 16)), source: auto }, &b).0, Outcome::NoOp("a song is on screen"));
    for a in [Action::SongNext, Action::SongPresent(k(1, 1))] {
        assert!(matches!(c.apply(Input::Action { action: a, source: auto }, &b).0, Outcome::NoOp(_)));
    }
    assert_eq!(live(&c), Some(k(0, 1)));
    act(&mut c, &b, Action::Clear);
    assert_eq!(heard(&mut c, &b), Outcome::Applied, "after Clear, Auto shows the next verse heard");
    assert_eq!(c.live_passage(), Some(j(3, 16)));
}

#[test]
fn each_desk_shows_its_own_preview() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    act(&mut c, &b, Action::PresentPreview);
    assert_eq!(live(&c), Some(k(0, 1)));
    c.apply(Input::DeskShown(Desk::Bible), &b);
    assert_eq!(live(&c), Some(k(0, 1)), "switching desks changes nothing on screen");
    act(&mut c, &b, Action::PresentPreview);
    assert_eq!(c.live_passage(), Some(j(3, 16)));
    // Back to the song after a verse: Next shows the Songs Preview.
    act(&mut c, &b, Action::SongNext);
    assert_eq!(live(&c), Some(k(0, 1)));
}

#[test]
fn live_and_a_translation_change_leave_the_song_alone() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::PreviewSet(j(3, 16)));
    act(&mut c, &b, Action::SongPresent(k(0, 2)));
    c.outputs_available = true;
    c.apply(Input::DeskShown(Desk::Bible), &b);
    act(&mut c, &b, Action::LiveSet(false));
    act(&mut c, &b, Action::LiveSet(true));
    assert_eq!(live(&c), Some(k(0, 2)), "not swapped for the Bible Preview");
    let rev = c.live.rev;
    act(&mut c, &b, Action::TranslationSet(TranslationCode::new("YOR").unwrap()));
    assert_eq!((c.live.rev, live(&c), c.live_page()), (rev, Some(k(0, 2)), (0, 1)));
    act(&mut c, &b, Action::LiveSet(false));
    act(&mut c, &b, Action::SessionNew);
    assert!(live(&c).is_none() && c.songs.last.is_none());
}

fn sung(c: &mut Core, b: &Fake, slide: CueKey) -> Outcome {
    let seen = c.live.rev;
    let (o, fx) = c.apply(Input::SongHeard { slide, seen }, b);
    assert_eq!(!fx.is_empty(), o == Outcome::Applied, "a refused move draws nothing");
    o
}

#[test]
fn the_singing_moves_the_song_only_when_follow_is_on() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::SongPresent(k(0, 1)));
    assert!(!c.songs.follow, "off at the start");
    assert_eq!(sung(&mut c, &b, k(0, 2)), Outcome::NoOp("following the singing is off"));
    act(&mut c, &b, Action::SongFollowToggle);
    assert_eq!(sung(&mut c, &b, k(0, 2)), Outcome::Applied);
    assert_eq!((live(&c), c.songs.preview.clone(), c.live.by_operator), (Some(k(0, 2)), Some(k(0, 2)), false));
    assert_eq!(sung(&mut c, &b, k(0, 2)), Outcome::NoOp("already on screen"));
    assert_eq!(sung(&mut c, &b, k(1, 1)), Outcome::NoOp("no such slide"), "never another song");
    act(&mut c, &b, Action::SongNext);
    assert_eq!(live(&c), Some(k(0, 3)), "the operator goes on from there");
}

#[test]
fn clear_black_and_a_newer_choice_stop_the_singing_from_moving_anything() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::SongFollowSet(true));
    assert!(matches!(sung(&mut c, &b, k(0, 1)), Outcome::NoOp(_)), "it never puts a song on an empty screen");
    act(&mut c, &b, Action::SongPresent(k(0, 1)));
    for (off, on) in [(Action::Black, Action::Black), (Action::Clear, Action::Restore)] {
        c.outputs_available = true;
        act(&mut c, &b, off);
        let before = c.live.clone();
        assert!(matches!(sung(&mut c, &b, k(0, 2)), Outcome::NoOp(_)));
        assert_eq!(c.live, before);
        act(&mut c, &b, on);
        assert_eq!(sung(&mut c, &b, k(0, 2)), Outcome::Applied);
        act(&mut c, &b, Action::SongPresent(k(0, 1)));
    }
    act(&mut c, &b, Action::LiveSet(false));
    assert_eq!(sung(&mut c, &b, k(0, 2)), Outcome::Applied, "practising with LIVE off");
    assert!(!c.on_air, "and it never turns LIVE on");
    let seen = c.live.rev;
    act(&mut c, &b, Action::SongPresent(k(0, 3)));
    assert_eq!(c.apply(Input::SongHeard { slide: k(0, 2), seen }, &b).0, Outcome::NoOp("the screen changed since"));
    act(&mut c, &b, Action::PresentPassage(j(3, 16)));
    assert!(matches!(sung(&mut c, &b, k(0, 2)), Outcome::NoOp(_)), "a verse is left alone");
}

#[test]
fn the_singing_and_the_preaching_are_kept_apart() {
    let (b, mut c) = desk();
    c.apply(Input::RunStarted(RunId(1)), &b);
    let hear = |c: &mut Core, utterance, text: &str, is_final| {
        let segment = Segment { utterance, text: text.into(), start_ms: 0, end_ms: 1, replayed: false };
        c.apply(Input::Transcript { segment, is_final, session: c.session, run: RunId(1) }, &b).1
    };
    let lines = |t: &Transcript| t.finals.iter().map(|l| l.text.to_string()).collect::<Vec<_>>();
    assert!(hear(&mut c, 1, "the river sings", true).is_empty(), "singing is not saved");
    hear(&mut c, 2, "open your", false);
    c.apply(Input::DeskShown(Desk::Bible), &b);
    assert_eq!(hear(&mut c, 2, "open your bibles", true).len(), 1);
    assert!(c.feeds.sung.partial.is_none());
    assert_eq!((lines(&c.feeds.sung), lines(&c.feeds.transcript)), (vec!["the river sings".to_string()], vec!["open your bibles".to_string()]));
    hear(&mut c, 1, "the river sings", true);
    assert_eq!(c.feeds.transcript.finals.len(), 1, "a line sent again does not change sides");
}

#[test]
fn the_song_is_followed_while_another_one_is_open() {
    let (b, mut c) = desk();
    act(&mut c, &b, Action::SongFollowSet(true));
    act(&mut c, &b, Action::SongPresent(k(0, 1)));
    // The next song is staged: Preview stays with it.
    act(&mut c, &b, Action::SongPreview(k(1, 1)));
    assert_eq!(sung(&mut c, &b, k(0, 2)), Outcome::Applied);
    assert_eq!(c.songs.preview, Some(k(1, 1)));
    // Quite another song takes its place on the desk.
    c.apply(Input::SongRun { run: vec![cue(7, 1, 1, "Verse 1", "x")].into(), preview: None }, &b);
    assert_eq!(sung(&mut c, &b, k(0, 3)), Outcome::Applied);
    assert_eq!((live(&c), c.songs.preview.clone()), (Some(k(0, 3)), Some(k(7, 1))));
}

#[test]
fn sung_words_are_never_taken_for_verses_while_following() {
    let (b, mut c) = desk();
    c.follow = true;
    act(&mut c, &b, Action::AutoSet(true));
    act(&mut c, &b, Action::SongFollowSet(true));
    act(&mut c, &b, Action::SongPresent(k(0, 1)));
    let preview = c.preview;
    assert_eq!(heard(&mut c, &b), Outcome::NoOp("following the singing"));
    act(&mut c, &b, Action::Clear);
    assert_eq!(heard(&mut c, &b), Outcome::NoOp("following the singing"), "the last words are still in the air");
    assert_eq!((c.preview, c.live_passage()), (preview, None));
    let later = Millis(c.now.0 + 31_000);
    c.apply_at(Input::Tick, later, &b);
    assert_eq!(heard(&mut c, &b), Outcome::Applied, "the sermon has begun");
}
