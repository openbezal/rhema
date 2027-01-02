//! Scenes for looking at the saved-data dialogs and banners over the demo desk:
//! `rhema --scene recovery --snap recovery.png --size 1512x945`.

use crate::services::themes::demo as demo_themes;
use rhema_core::{Action, OperatorVia, OutputId, OutputKind, Passage};
use rhema_ui::AppState;
use rhema_ui::data::{
    self, Dialog, NewSession, RemoteCommand, RemoteSettings, RemoteState, Secret, SessionCounts, SessionFormat,
    SummaryKind, SummaryLine,
};
use rhema_ui::listening::Bar;
use rhema_ui::setup::{Amount, Part, Stage};
use rhema_ui::update::Stage as Update;
use rhema_ui::settings::{self, KeyCheck, KeyState, MicChoice, MicInfo, MicOptions, MicTest, Section};

use crate::demo;

/// The first start, with this much of the suggestions here.
fn setup_part(s: &mut AppState, stage: Stage, suggestions: u64) {
    demo::seed(s);
    let first = |all| Amount { have: if stage == Stage::Offline { 0 } else { all }, all };
    s.setup.parts = [first(12_300_000), first(2_000_000), Amount { have: suggestions, all: 40_000_000 }];
    s.setup.stage = stage;
    s.setup.open = true;
}

pub type Scene = (&'static str, fn(&mut AppState));

pub const SCENES: &[Scene] = &[
    ("demo", demo::seed),
    ("trouble", demo::trouble),
    ("blocked", demo::blocked),
    ("themes", demo_themes::gallery),
    ("theme-builder", demo_themes::builder),
    ("theme-fade", demo_themes::builder_fade),
    ("theme-video", demo_themes::builder_video),
    ("themes-video", demo_themes::gallery_video),
    ("desk-video", demo_themes::desk_video),
    ("setup", |s| setup_part(s, Stage::Getting(Part::Suggestions), 21_000_000)),
    ("setup-offline", |s| setup_part(s, Stage::Offline, 0)),
    ("setup-ready", |s| setup_part(s, Stage::Rest, 40_000_000)),
    ("settings-library", |s| {
        setup_part(s, Stage::Getting(Part::Suggestions), 21_000_000);
        s.setup.open = false;
        settings::open(s, Section::Hymnals);
    }),
    ("outputs", |s| {
        demo::seed(s);
        rhema_ui::present(s, Passage { book: 43, chapter: 3, start: 16, end: 16 });
        rhema_ui::outputs::open(s, Some(OutputId(2)));
    }),
    ("outputs-apart", |s| {
        outputs_apart(s);
        rhema_ui::outputs::open(s, Some(OutputId(1)));
    }),
    ("bible-apart", |s| {
        outputs_apart(s);
        s.ui.product = rhema_ui::Product::Bible;
        rhema_ui::songs::show_desk(s);
    }),
    ("songs-apart", outputs_apart),
    ("outputs-songs", |s| {
        s.outputs.settings.outputs.iter_mut().for_each(|o| match o.id.0 {
            1 => o.set_theme(rhema_core::Desk::Songs, rhema_program::theme::MODERN_LIGHT.into()),
            2 => o.songs = false,
            _ => o.bible = false,
        });
        let settings = s.outputs.settings.clone();
        rhema_ui::outputs::load(s, settings);
        rhema_ui::outputs::open(s, Some(OutputId(1)));
        s.outputs.editing_for = rhema_core::Desk::Songs;
    }),
    ("outputs-omt", |s| {
        demo::seed(s);
        rhema_ui::present(s, Passage { book: 43, chapter: 3, start: 16, end: 16 });
        rhema_ui::outputs::open(s, None);
        rhema_ui::outputs::add(s, OutputKind::Omt);
    }),
    // Esther 8:9: whole on the projector, in parts on the lower thirds.
    ("long-verse", |s| {
        demo::seed(s);
        let esther = Passage { book: 17, chapter: 8, start: 9, end: 9 };
        rhema_ui::present(s, esther);
    }),
    ("long-verse-end", |s| {
        demo::seed(s);
        rhema_ui::present(s, Passage { book: 17, chapter: 8, start: 9, end: 9 });
        rhema_ui::dispatch(s, Action::VerseNext, OperatorVia::Ui);
    }),
    ("finder", |s| {
        demo::seed(s);
        rhema_ui::finder::begin(s, "");
    }),
    ("finder-words", |s| {
        crate::demo_songs::show(s);
        rhema_ui::finder::begin(s, "mercy");
    }),
    ("songs", crate::demo_songs::show),
    ("songs-following", crate::demo_songs::following),
    ("songs-following-lost", crate::demo_songs::following_lost),
    ("songs-hymnals", crate::demo_songs::hymnals),
    ("songs-edit", crate::demo_songs::edit),
    ("songs-text", crate::demo_songs::quick),
    ("songs-leaving", crate::demo_songs::leaving),
    ("songs-import", crate::demo_songs::import),
    ("songs-find", crate::demo_songs::find),
    ("songs-singers", crate::demo_songs::singers),
    ("songs-no-words", crate::demo_songs::no_words),
    ("settings", |s| settings(s, Section::Listening)),
    ("settings-language", |s| {
        settings(s, Section::Listening);
        s.ui.mic.language = "yo";
        s.ui.settings.languages_open = true;
    }),
    ("settings-no-key", |s| {
        settings(s, Section::Listening);
        s.ui.settings.key = KeyState::Missing;
        s.ui.settings.test = MicTest::Off;
    }),
    ("settings-verses", |s| settings(s, Section::Verses)),
    ("settings-books", |s| {
        settings(s, Section::Books);
        rhema_ui::settings::rename_book(s, 19, "Psalm");
        rhema_ui::settings::rename_book(s, 22, "Song of Songs");
    }),
    ("settings-hymnals", crate::demo_songs::hymnal_settings),
    ("settings-remote", |s| settings(s, Section::Remote)),
    ("settings-remote-ask", |s| {
        settings(s, Section::Remote);
        s.ui.data.remote.other_devices = false;
        s.ui.settings.ask_network = true;
    }),
    ("settings-remote-off", |s| {
        settings(s, Section::Remote);
        s.ui.data.remote = RemoteSettings::default();
        s.ui.data.remote_state = RemoteState::Off;
        s.ui.data.commands.clear();
    }),
    ("settings-data", |s| settings(s, Section::Data)),
    ("settings-shortcuts", |s| settings(s, Section::Shortcuts)),
    ("shortcuts-sheet", |s| {
        demo::seed(s);
        s.ui.help_open = true;
    }),
    ("settings-about", |s| {
        settings(s, Section::About);
        s.update.stage = Update::Latest;
    }),
    ("update-getting", |s| {
        settings(s, Section::About);
        s.update.stage = Update::Getting { version: "0.5.0".into(), have: 12_400_000, all: 27_900_000 };
    }),
    ("update-ready", |s| {
        demo::seed(s);
        s.core.on_air = false;
        s.core.listening = false;
        s.core.run = None;
        s.listening.bar = Bar::Stopped { ms: 1_452_000 };
        s.update.stage = Update::Ready("0.5.0".into());
    }),
    ("import", |s| {
        open(
            s,
            Dialog::Import {
                has_key: true,
                move_key: true,
                later: false,
            },
        )
    }),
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

/// Settings as a church that has been running for a while sees them. Everything here is made up.
fn settings(s: &mut AppState, section: Section) {
    demo::seed(s);
    s.ui.data.folder = Some("/Users/media/Library/Application Support/Rhema".into());
    s.ui.data.old_app = true;
    if section == Section::Listening {
        s.core.listening = false;
        s.core.run = None;
        s.listening.bar = Bar::Stopped { ms: 1_452_000 };
    }
    let mic = |name: &str, channels, is_default| MicInfo {
        id: format!("coreaudio:{name}"),
        name: name.into(),
        channels,
        is_default,
    };
    s.ui.mic = MicOptions {
        device: Some(MicChoice { id: "coreaudio:Scarlett 2i2 USB".into(), name: "Scarlett 2i2 USB".into() }),
        gain: 35,
        ..MicOptions::default()
    };
    data::set_remote(
        s,
        RemoteSettings { http: true, osc: true, other_devices: true,
            osc_from: vec![[192, 168, 1, 31].into()], ..RemoteSettings::default() },
    );
    s.ui.data.remote_state = RemoteState::On {
        http: Some("0.0.0.0:8080".into()),
        osc: Some("0.0.0.0:8000".into()),
        host: Some("192.168.1.24".into()),
        token: Some(Secret::new("demo-code")),
    };
    // A minute of a service, newest last.
    for (at, way, command, said) in [
        (0, "HTTP", "on_air", "applied"),
        (9, "HTTP", "show", "applied"),
        (21, "OSC", "next", "applied"),
        (30, "OSC", "next", "applied"),
        (38, "HTTP", "prev", "applied"),
        (52, "HTTP", "clear", "applied"),
    ] {
        s.ui.data.received(RemoteCommand {
            at_ms: 1_798_362_120_000 + at * 1000,
            way: way.into(),
            from: if way == "OSC" { "192.168.1.31" } else { "192.168.1.40" }.into(),
            command: command.into(),
            said: said.into(),
        });
    }
    settings::open(s, section);
    let ui = &mut s.ui.settings;
    ui.key = KeyState::Saved;
    ui.key_check = KeyCheck::Good;
    ui.mics = Some(Ok(vec![
        mic("MacBook Pro Microphone", 1, true),
        mic("Scarlett 2i2 USB", 2, false),
        mic("X32 Mixer", 32, false),
    ]));
    ui.test = MicTest::On("Scarlett 2i2 USB".into());
    ui.meter.set(0.58);
}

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

/// A verse on the output picked on the Bible page, and a song on the one picked on the Songs page.
fn outputs_apart(s: &mut AppState) {
    demo::seed(s);
    let mut settings = s.outputs.settings.clone();
    settings.set_monitor(rhema_core::Desk::Bible, OutputId(1));
    settings.set_monitor(rhema_core::Desk::Songs, OutputId(3));
    rhema_ui::outputs::load(s, settings);
    let shows = rhema_core::OutputsShow { bible_alone: true, songs_alone: true, both: true };
    rhema_ui::apply(s, rhema_core::Input::OutputsShow(shows));
    rhema_ui::present(s, Passage { book: 43, chapter: 3, start: 16, end: 16 });
    crate::demo_songs::show(s);
}
