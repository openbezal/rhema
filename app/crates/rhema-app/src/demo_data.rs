//! Scenes for looking at the saved-data dialogs and banners over the demo desk:
//! `rhema --scene recovery --snap recovery.png --size 1512x945`.

use crate::services::themes::demo as demo_themes;
use rhema_ui::AppState;
use rhema_ui::data::{Dialog, NewSession, SessionCounts, SessionFormat, SummaryKind, SummaryLine};

use crate::demo;

pub type Scene = (&'static str, fn(&mut AppState));

pub const SCENES: &[Scene] = &[
    ("demo", demo::seed),
    ("trouble", demo::trouble),
    ("blocked", demo::blocked),
    ("themes", demo_themes::gallery),
    ("theme-builder", demo_themes::builder),
    ("import", |s| open(s, Dialog::Import { has_key: true, move_key: true })),
    ("import-summary", |s| open(s, summary())),
    ("choose-translation", |s| {
        let reason = "MSG is not installed. Pick the one to show on screen instead.".into();
        open(s, Dialog::ChooseTranslation { reason, import: None });
    }),
    ("recovery", |s| open(s, Dialog::Recovery(counts(2)))),
    ("new-session", |s| {
        open(s, review());
        s.core.on_air = false;
        s.core.listening = false;
        s.core.run = None;
    }),
    ("new-session-blocked", |s| open(s, review())),
    ("reset-settings", |s| open(s, Dialog::ResetSettings)),
    ("banners", |s| {
        demo::seed(s);
        s.ui.data.unreadable = Some("/".into());
        s.ui.data.not_saving = Some("database or disk is full".into());
    }),
];

fn open(s: &mut AppState, d: Dialog) {
    demo::seed(s);
    s.ui.data.open(d);
}

fn counts(unreadable: usize) -> SessionCounts {
    SessionCounts {
        // Sunday 27 December 2026.
        started_ms: 1_798_362_120_000,
        transcript: 412,
        queue: 6,
        direct: 9,
        paraphrases: 4,
        unreadable,
        file_name: "Rhema 2026-12-27 09.02".into(),
    }
}

fn review() -> Dialog {
    Dialog::NewSession(NewSession {
        counts: counts(0),
        recovered: false,
        changed: false,
        saved: vec![SessionFormat::Text],
        error: None,
        busy: false,
    })
}

fn summary() -> Dialog {
    let line = |what: &str, note: &str, kind| SummaryLine { what: what.into(), note: note.into(), kind };
    Dialog::ImportSummary(vec![
        line("Microphone", "Matched \"MacBook Pro Microphone\" by name; confirm it in Settings", SummaryKind::Check),
        line("Microphone level", "Converted to 3.5 dB", SummaryKind::Changed),
        line("Transcription", "Deepgram: local Whisper is not in this version", SummaryKind::Changed),
        line("Auto", "Auto on", SummaryKind::Kept),
        line("Auto confidence", "0.85", SummaryKind::Kept),
        line(
            "Deepgram key",
            "Moved to this computer’s password store. The previous Rhema still has its copy; delete its data if \
             you want that gone.",
            SummaryKind::Kept,
        ),
        line("Translation", "Choose it in the next step", SummaryKind::Skipped),
        line("Outputs", "Set up displays and NDI again in Outputs", SummaryKind::Skipped),
    ])
}
