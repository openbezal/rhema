//! Running a case and checking its expectations.

use super::*;

/// The result of running one case.
#[derive(Debug)]
pub struct Report {
    pub name: String,
    pub failures: Vec<String>,
    pub checks: usize,
    pub metrics: Metrics,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

pub(super) fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// Run a case and check its expectations. A case that is not valid fails; it never panics and
/// its bad events are never skipped.
pub fn run_case(case: &Case) -> Report {
    if let Err(e) = case.validate() {
        return Report {
            name: case.meta.name.clone(),
            failures: vec![e.to_string()],
            checks: 0,
            metrics: Metrics::default(),
        };
    }
    let installed: Vec<&str> = if case.meta.installed.is_empty() {
        vec![case.meta.primary_translation.as_str()]
    } else {
        case.meta.installed.iter().map(String::as_str).collect()
    };
    let ms = case.meta.settings.clone();
    let mut s = Session::new(&case.meta.primary_translation, &installed, |st| {
        st.follow_reading = ms.follow_reading;
        st.voice_translation = ms.voice_translation;
    });
    s.set_auto(ms.auto);
    s.set_follow(ms.follow);
    for e in &case.events {
        s.event(e);
    }
    check(case, &s)
}

pub(super) fn check(case: &Case, s: &Session) -> Report {
    let mut failures = Vec::new();
    let mut m = Metrics::default();
    let mut checks = 0;
    let utt_of = |sel: &str| sel.strip_prefix("utt:").and_then(|n| n.parse::<u64>().ok());
    let mut labelled: Vec<Passage> = Vec::new();
    for (i, x) in case.expect.iter().enumerate() {
        let line = i + 1;
        let mut fail = |msg: String| failures.push(format!("expect line {line}: {msg}"));
        let selected: Vec<Emitted> = if let Some(sel) = &x.after {
            match utt_of(sel) {
                Some(u) => s
                    .log
                    .iter()
                    .filter(|l| l.emitted.utterance == Some(u))
                    .map(|l| l.emitted.clone())
                    .collect(),
                None => {
                    fail(format!("bad selector {sel:?}"));
                    continue;
                }
            }
        } else if let Some(by) = x.by_ms {
            s.log
                .iter()
                .filter(|l| l.t_ms <= by)
                .map(|l| l.emitted.clone())
                .collect()
        } else if let Some([a, b]) = x.window_ms {
            s.log
                .iter()
                .filter(|l| l.t_ms >= a && l.t_ms <= b)
                .map(|l| l.emitted.clone())
                .collect()
        } else {
            s.log.iter().map(|l| l.emitted.clone()).collect()
        };
        let paraphrase = x.list.as_deref() == Some("paraphrase");
        let cards = direct(&selected);
        let paras = paraphrases(&selected);
        for r in &x.must {
            checks += 1;
            let Some(p) = parse_ref(r) else {
                fail(format!("bad reference {r:?}"));
                continue;
            };
            if paraphrase {
                m.paraphrase_queries += 1;
                match paras.iter().position(|(v, _)| *v == p.first()) {
                    Some(k) => {
                        m.paraphrase_r1 += usize::from(k == 0);
                        m.paraphrase_r5 += usize::from(k < 5);
                        if k < 10 {
                            m.paraphrase_rr += 1.0 / (k + 1) as f64;
                        }
                    }
                    None => fail(format!(
                        "paraphrase {r} missing; got {:?}",
                        paras.iter().map(|(v, _)| fmt_pos(v)).collect::<Vec<_>>()
                    )),
                }
            } else {
                labelled.push(p);
                if !cards.contains(&p) {
                    fail(format!(
                        "direct {r} missing; got {:?}",
                        cards.iter().map(fmt_ref).collect::<Vec<_>>()
                    ));
                }
            }
        }
        for pat in &x.must_not {
            checks += 1;
            // A pattern that names no book or reference can never match: fail, do not pass.
            let valid = match pat {
                Pattern::Ref(r) => parse_ref(r).is_some(),
                Pattern::Book { book, .. } => canon::book_by_usfm(book).is_some(),
            };
            if !valid {
                fail(format!("bad must_not pattern {pat:?}"));
                continue;
            }
            if let Some(bad) = cards.iter().find(|c| pattern_matches(pat, c)) {
                fail(format!("unexpected direct {}", fmt_ref(bad)));
            }
        }
        if x.none == Some(true) {
            checks += 1;
            if paraphrase && !paras.is_empty() {
                fail(format!(
                    "expected no paraphrases, got {:?}",
                    paras.iter().map(|(v, _)| fmt_pos(v)).collect::<Vec<_>>()
                ));
            }
            if !paraphrase && !cards.is_empty() {
                fail(format!(
                    "expected no direct cards, got {:?}",
                    cards.iter().map(fmt_ref).collect::<Vec<_>>()
                ));
            }
        }
        if let Some(n) = x.count {
            checks += 1;
            let got = if paraphrase { paras.len() } else { cards.len() };
            if got != n {
                fail(format!("expected {n} cards, got {got}"));
            }
        }
        if let Some(first) = &x.first {
            checks += 1;
            m.paraphrase_queries += 1;
            let want = parse_ref(first).map(|p| p.first());
            match paras.iter().position(|(v, _)| Some(*v) == want) {
                Some(k) => {
                    m.paraphrase_r1 += usize::from(k == 0);
                    m.paraphrase_r5 += usize::from(k < 5);
                    if k < 10 {
                        m.paraphrase_rr += 1.0 / (k + 1) as f64;
                    }
                    if k != 0 {
                        fail(format!(
                            "top paraphrase is {:?}, wanted {first}",
                            paras.first().map(|(v, _)| fmt_pos(v))
                        ));
                    }
                }
                None => fail(format!("paraphrase {first} missing")),
            }
        }
        if let Some(reason) = &x.reason {
            checks += 1;
            if paras.first().map(|(_, r)| reason_name(*r)) != Some(reason.as_str()) {
                fail(format!(
                    "top paraphrase reason {:?}, wanted {reason}",
                    paras.first().map(|(_, r)| reason_name(*r))
                ));
            }
        }
        let snapshot = x
            .after
            .as_deref()
            .and_then(utt_of)
            .and_then(|u| s.snapshots.iter().rev().find(|sn| sn.utt == u));
        if let Some(want) = &x.reading {
            checks += 1;
            m.reading_expected += 1;
            let got = match (&x.after, snapshot) {
                (Some(_), Some(sn)) => sn.reading,
                _ => s.detector.reading_position(),
            };
            if got.map(|g| fmt_pos(&g)).as_deref() == Some(want.as_str()) {
                m.reading_right += 1;
            } else {
                fail(format!(
                    "reading at {:?}, wanted {want}",
                    got.map(|g| fmt_pos(&g))
                ));
            }
        }
        if let Some(want) = &x.live {
            checks += 1;
            let got = match (&x.after, snapshot) {
                (Some(_), Some(sn)) => sn.live,
                _ => s.core.live_passage(),
            };
            let got_s = got.map_or("clear".to_owned(), |p| fmt_ref(&p));
            if got_s != *want {
                fail(format!("Live is {got_s}, wanted {want}"));
            }
        }
        if let Some(max) = x.live_changes {
            // With no window, the whole replay.
            let [a, b] = x.window_ms.unwrap_or([0, u64::MAX]);
            checks += 1;
            let n = s
                .live_changes
                .iter()
                .filter(|(t, _)| *t >= a && *t <= b)
                .count();
            if n > max.max {
                fail(format!("{n} Live changes in [{a}, {b}], max {}", max.max));
            }
        }
        for w in &x.withdrawn {
            checks += 1;
            let p = parse_ref(w);
            if !selected.iter().any(
                |e| matches!(e.event, DetectionEvent::Withdrawn { passage } if Some(passage) == p),
            ) {
                fail(format!("{w} not withdrawn"));
            }
        }
        if !x.advances.is_empty() {
            checks += 1;
            let got: Vec<String> = advances(&selected).iter().map(fmt_ref).collect();
            if got != x.advances {
                fail(format!("advances {got:?}, wanted {:?}", x.advances));
            }
        }
        if let Some(st) = &x.staged {
            checks += 1;
            let ok = selected.iter().any(|e| matches!(&e.event, DetectionEvent::Reading(ReadingEvent::Staged { passage }) if fmt_ref(passage) == *st));
            if !ok {
                fail(format!("{st} not staged"));
            }
        }
        if let Some(sw) = &x.switch {
            checks += 1;
            let got: Vec<String> = selected
                .iter()
                .filter_map(|e| {
                    if let DetectionEvent::TranslationSwitch { code } = &e.event {
                        Some(code.to_string())
                    } else {
                        None
                    }
                })
                .collect();
            if sw.is_empty() {
                m.spurious_switches += got.len();
                if !got.is_empty() {
                    fail(format!("unexpected switch {got:?}"));
                }
            } else {
                m.switches_expected += 1;
                if got.iter().any(|g| g == sw) {
                    m.switches_right += 1;
                } else {
                    fail(format!("switch {got:?}, wanted {sw}"));
                }
            }
        }
        if let Some(u) = x.unavailable {
            checks += 1;
            let got = selected
                .iter()
                .any(|e| matches!(e.event, DetectionEvent::TranslationUnavailable { .. }));
            if got != u {
                fail(format!("unavailable notice {got}, wanted {u}"));
            }
        }
        if let Some(max) = x.history_max {
            checks += 1;
            let n = s.detector.history().count();
            if n > max {
                fail(format!("history {n} > {max}"));
            }
        }
        if let Some(max) = x.buffer_max {
            checks += 1;
            if s.buffer_max > max {
                fail(format!("reading buffer peaked at {} > {max}", s.buffer_max));
            }
        }
    }
    // Metrics.
    let all_cards: Vec<(Millis, Passage)> = s
        .log
        .iter()
        .filter_map(|l| {
            if let DetectionEvent::Direct(c) = &l.emitted.event {
                Some((l.t_ms, c.passage))
            } else {
                None
            }
        })
        .collect();
    let withdrawn: Vec<Passage> = s
        .log
        .iter()
        .filter_map(|l| {
            if let DetectionEvent::Withdrawn { passage } = l.emitted.event {
                Some(passage)
            } else {
                None
            }
        })
        .collect();
    let kept: Vec<Passage> = all_cards
        .iter()
        .map(|(_, p)| *p)
        .filter(|p| !withdrawn.contains(p))
        .collect();
    m.direct_emitted = kept.len();
    m.direct_true = kept.iter().filter(|p| labelled.contains(p)).count();
    labelled.sort_by_key(|p| (p.book, p.chapter, p.start, p.end));
    labelled.dedup();
    m.direct_labelled = labelled.len();
    m.direct_found = labelled.iter().filter(|p| kept.contains(p)).count();
    let reading_labels: Vec<Passage> = case
        .expect
        .iter()
        .filter_map(|x| x.reading.as_deref().and_then(parse_ref))
        .collect();
    let live_labels: Vec<Passage> = case
        .expect
        .iter()
        .filter_map(|x| x.live.as_deref().and_then(parse_ref))
        .collect();
    m.false_auto_presents = s
        .live_changes
        .iter()
        .filter_map(|(_, p)| *p)
        .filter(|p| !labelled.contains(p) && !reading_labels.contains(p) && !live_labels.contains(p))
        .filter(|p| !case.events.iter().any(|e| matches!(e, Event::Operator { reference: Some(r), .. } if parse_ref(r) == Some(*p))))
        .count();
    let mut us = s.partial_us.clone();
    us.sort_unstable();
    m.compute_us = [
        percentile(&us, 0.50),
        percentile(&us, 0.95),
        percentile(&us, 0.99),
    ];
    m.peak_buffer_bytes = s.buffer_max;
    m.end_history = s.detector.history().count();
    m.panics = s.panics;
    if s.panics > 0 {
        failures.push(format!("{} panic(s)", s.panics));
    }
    Report {
        name: case.meta.name.clone(),
        failures,
        checks,
        metrics: m,
    }
}

/// Load and run every case under `dir` (a case directory, or a directory of case directories).
pub fn run_dir(dir: &Path) -> Result<Vec<Report>, ReplayError> {
    if dir.join("meta.json").exists() {
        return Ok(vec![run_case(&Case::load(dir)?)]);
    }
    let mut dirs: Vec<_> = std::fs::read_dir(dir)
        .map_err(|source| ReplayError::Io {
            path: dir.display().to_string(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("meta.json").exists())
        .collect();
    dirs.sort();
    dirs.iter()
        .map(|d| Case::load(d).map(|c| run_case(&c)))
        .collect()
}
