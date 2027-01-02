//! Choosing another translation: only those in use are in memory, and nobody can tell.

use std::sync::Arc;

use rhema_core::{Action, OperatorVia};

use super::*;
use crate::bible::LiveBible;
use crate::bible::tests::{CODES, WEPT, code, six, wept};

/// The words on screen: the first language, then the second.
fn words(rt: &Runtime<AppState>) -> (String, Option<String>) {
    match &rt.state.core.live.content {
        LiveContent::Scripture { verses, .. } => (verses[0].primary.to_string(), verses[0].secondary.as_ref().map(ToString::to_string)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_verse_on_screen_changes_at_once_to_any_translation() {
    let dir = tempfile::tempdir().unwrap();
    let bible = Arc::new(LiveBible::new(six(dir.path())));
    let setup = crate::Setup { bible: Some(bible), ..Default::default() };
    let mut rt = crate::app(setup, |_| None).headless_runtime((1512.0, 945.0), Env::new(true, 1.0));
    settle(&mut rt);
    let act = |rt: &mut Runtime<AppState>, a: Action| rt.update(|s, _| assert_eq!(rhema_ui::dispatch(s, a, OperatorVia::Ui), rhema_core::Outcome::Applied));
    act(&mut rt, Action::PresentPassage(Passage::verse(WEPT)));
    // Twice round, so each is chosen both before it was ever loaded and after it was put away.
    for (i, c) in CODES.iter().enumerate().chain(CODES.iter().enumerate()) {
        act(&mut rt, Action::SecondarySet(None));
        act(&mut rt, Action::TranslationSet(code(c)));
        assert_eq!(words(&rt), (wept(c), None), "without waiting for anything");
        let second = CODES[(i + 3) % CODES.len()];
        act(&mut rt, Action::SecondarySet(Some(code(second))));
        assert_eq!(words(&rt), (wept(c), Some(wept(second))));
        rt.frame(1.0 / 60.0);
        assert!(rt.find("verse-43-11-35").is_some());
    }
}
