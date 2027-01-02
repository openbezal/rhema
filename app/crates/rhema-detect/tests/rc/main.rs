//! The named regression cases of `docs/rewrite/03-detection.md` §5.2, table-driven on the replay
//! clock. Each test is named after its RC id. Finals unless a step says partial.

use rhema_core::{PassageRef, TranslationCode};
use rhema_detect::clock::Clock;
use rhema_detect::paraphrase::{self, VectorHit};
use rhema_detect::replay::{Session, advances, direct, fmt_ref, paraphrases, parse_ref};
use rhema_detect::testing::{FixtureBible, FixtureSearch};
use rhema_detect::{DetectionEvent, Emitted, Origin, ReadingEvent, Reason, books_mentioned};

fn d(ev: &[Emitted]) -> Vec<String> {
    direct(ev).iter().map(fmt_ref).collect()
}

fn adv(ev: &[Emitted]) -> Vec<String> {
    advances(ev).iter().map(fmt_ref).collect()
}

/// Say `text` 3 s after the previous utterance.
fn next(s: &mut Session, text: &str) -> Vec<Emitted> {
    let t = s.clock.now_ms() + 3_000;
    s.at(t).say(text)
}

fn partial_next(s: &mut Session, text: &str) -> Vec<Emitted> {
    let t = s.clock.now_ms() + 500;
    s.at(t).partial(text)
}

/// Fresh session, each text 3 s apart; the direct cards of each step.
fn steps(texts: &[&str]) -> Vec<Vec<String>> {
    let mut s = Session::kjv();
    texts.iter().map(|t| d(&next(&mut s, t))).collect()
}

/// Fresh session after `setup` was accepted.
fn after(setup: &str) -> Session {
    let mut s = Session::kjv();
    let got = d(&s.at(0).say(setup));
    assert_eq!(got.len(), 1, "setup {setup:?} gave {got:?}");
    s
}

fn one(text: &str) -> Vec<String> {
    steps(&[text]).remove(0)
}

fn v(refs: &[&str]) -> Vec<String> {
    refs.iter().map(|r| (*r).to_owned()).collect()
}

fn reading(s: &Session) -> Option<String> {
    s.detector
        .reading_position()
        .map(|r| fmt_ref(&rhema_core::Passage::verse(r)))
}

const NONE: &[&str] = &[];

mod commands;
mod context;
mod hijack;
mod paraphrases;
mod reading;
mod references;
mod validation;
