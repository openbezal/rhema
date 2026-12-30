//! Saved settings, the session journal and remote control, as the desk sees them: the questions the
//! operator is asked, the banners, and the requests and answers exchanged with the services in
//! `rhema-app`. The desk never touches a file; it sends a [`DataRequest`] through the
//! [`EffectSink`](crate::EffectSink) and is told what happened by a [`DataEvent`].

use std::net::IpAddr;
use std::path::PathBuf;

use rhema_core::{Action, Input, OperatorVia, Outcome, OutputSettings, Preferences, SavedSession, TranslationCode};
use rune::{FileDialogOptions, LocalTime, Tx};

use crate::{AppState, apply, dispatch};

/// Session files the operator can save (STT-65, STT-69).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionFormat {
    /// Everything, for opening in Rhema again.
    Full,
    /// The transcript as plain text.
    Text,
}

impl SessionFormat {
    fn extension(self) -> &'static str {
        match self {
            SessionFormat::Full => "json",
            SessionFormat::Text => "txt",
        }
    }
}

/// What a session holds, for the Recovery and New session questions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionCounts {
    /// When it began, in Unix milliseconds.
    pub started_ms: i64,
    pub transcript: usize,
    pub queue: usize,
    pub direct: usize,
    pub paraphrases: usize,
    /// Entries that could not be read and are left out.
    pub unreadable: usize,
    /// Suggested file name, without an extension.
    pub file_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SummaryKind {
    Check,
    Changed,
    Kept,
    Skipped,
}

/// One line of the "what was brought over" summary (DATA-71).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummaryLine {
    pub what: String,
    pub note: String,
    pub kind: SummaryKind,
}

/// Remote control settings (CTL §3). Off, and this computer only, until the operator says otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSettings {
    pub on: bool,
    pub other_devices: bool,
    pub http_port: u16,
    pub osc_port: u16,
    /// When not empty, OSC from any other address is ignored.
    pub osc_from: Vec<IpAddr>,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self { on: false, other_devices: false, http_port: 8080, osc_port: 8000, osc_from: Vec::new() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RemoteState {
    #[default]
    Off,
    On {
        http: String,
        osc: String,
        /// What another device must send; `None` when only this computer can connect.
        token: Option<String>,
    },
    Failed(String),
}

/// What must hold before preferences can be imported (DATA-64).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportReady {
    pub stopped: bool,
    pub off_air: bool,
}

/// What the desk asks the data services to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataRequest {
    /// The next input brings the saved preferences; changes after it are worth saving.
    PreferencesArrived,
    /// The operator picked a translation in the blocking question.
    TranslationChosen,
    ImportOldApp { move_key: bool },
    StartFresh,
    ContinueSession,
    ReviewRecovered,
    ReviewSession,
    /// Take a copy of the session now, then answer with [`DataEvent::Captured`].
    CaptureSession,
    ExportSession { format: SessionFormat, path: PathBuf },
    CommitSession,
    /// The journal moved to a new session but `Core` could not; keep writing what it holds.
    SessionKept,
    ExportReadable(PathBuf),
    ResetProfile,
    ExportPreferences(PathBuf),
    /// Settings or themes saved by Rhema. `primary` answers "that translation is not installed".
    ImportFile { path: PathBuf, primary: Option<TranslationCode>, ready: ImportReady },
    ExportDiagnostics(PathBuf),
    Remote { settings: RemoteSettings, save: bool },
    /// The operator changed an output: save them all.
    Outputs(OutputSettings),
}

/// What the data services tell the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataEvent {
    /// Saved preferences, at launch or after an import.
    Preferences(Preferences),
    OfferImport { has_key: bool },
    Imported { summary: Vec<SummaryLine> },
    ChooseTranslation { reason: String, import: Option<PathBuf> },
    Recovered(SessionCounts),
    /// `clock_ms` is how long ago the session began, so "4 min ago" stays true.
    Restored { session: Box<SavedSession>, clock_ms: u64 },
    Review { counts: SessionCounts, recovered: bool, changed: bool },
    Captured { file_name: String },
    Exported(SessionFormat),
    Committed { recovered: bool },
    CommitFailed(String),
    SettingsUnreadable { dir: PathBuf },
    SettingsReset,
    /// Why the transcript is not being saved, or `None` once it is again (STT-64).
    NotSaving(Option<String>),
    Remote(RemoteSettings),
    /// Saved outputs, at launch.
    Outputs(OutputSettings),
    RemoteState(RemoteState),
    Message(String),
}

/// A question or a summary in front of the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    Import { has_key: bool, move_key: bool },
    ImportSummary(Vec<SummaryLine>),
    ChooseTranslation { reason: String, import: Option<PathBuf> },
    NewSession(NewSession),
    Recovery(SessionCounts),
    ResetSettings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSession {
    pub counts: SessionCounts,
    /// The session was left by the last run, so nothing on the desk changes.
    pub recovered: bool,
    /// It changed after the operator last looked.
    pub changed: bool,
    pub saved: Vec<SessionFormat>,
    pub error: Option<String>,
    pub busy: bool,
}

impl Dialog {
    /// Settings questions come before the session question that depends on them.
    fn rank(&self) -> u8 {
        match self {
            Dialog::ResetSettings => 0,
            Dialog::Import { .. } => 1,
            Dialog::ImportSummary(_) => 2,
            Dialog::ChooseTranslation { .. } => 3,
            Dialog::NewSession(_) => 4,
            Dialog::Recovery(_) => 5,
        }
    }
}

#[derive(Default)]
pub struct DataUi {
    /// Open questions, the one on screen first.
    dialogs: Vec<Dialog>,
    /// Saved preferences have arrived.
    pub loaded: bool,
    /// The settings file could not be read: nothing is saved until it is reset (DATA-52).
    pub unreadable: Option<PathBuf>,
    pub not_saving: Option<String>,
    pub remote: RemoteSettings,
    pub remote_state: RemoteState,
}

impl DataUi {
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialogs.first()
    }

    /// Asks a question, in its place among the ones already waiting.
    pub fn open(&mut self, d: Dialog) {
        self.dialogs.retain(|o| o.rank() != d.rank());
        let at = self.dialogs.iter().position(|o| o.rank() > d.rank()).unwrap_or(self.dialogs.len());
        self.dialogs.insert(at, d);
    }

    fn close(&mut self) {
        if !self.dialogs.is_empty() {
            self.dialogs.remove(0);
        }
    }

    fn new_session(&mut self) -> Option<&mut NewSession> {
        self.dialogs.iter_mut().find_map(|d| match d {
            Dialog::NewSession(n) => Some(n),
            _ => None,
        })
    }

    pub fn toggle_move_key(&mut self) {
        if let Some(Dialog::Import { move_key, .. }) = self.dialogs.first_mut() {
            *move_key = !*move_key;
        }
    }
}

pub fn ask(s: &mut AppState, req: DataRequest) {
    s.services.effects.data(req);
}

/// Answers the question on screen: closes it and sends the request.
pub fn answer(s: &mut AppState, req: DataRequest) {
    s.ui.data.close();
    ask(s, req);
}

/// Escape. Questions that need an answer stay.
pub fn dismiss(s: &mut AppState) {
    match s.ui.data.dialog() {
        Some(Dialog::NewSession(n)) if n.busy => {}
        Some(Dialog::NewSession(_) | Dialog::ImportSummary(_) | Dialog::ResetSettings) => s.ui.data.close(),
        Some(Dialog::ChooseTranslation { import: Some(_), .. }) => s.ui.data.close(),
        _ => {}
    }
}

/// New session: shows what is in this one before anything is cleared (STT-65).
pub fn open_new_session(s: &mut AppState) {
    ask(s, DataRequest::ReviewSession);
}

pub fn open_reset(s: &mut AppState) {
    s.ui.data.open(Dialog::ResetSettings);
}

/// The first thing in the way of a new session (STT-66), if any.
pub fn new_session_blocker(s: &AppState) -> Option<&'static str> {
    if s.core.listening || s.core.run.is_some() {
        Some("Stop transcription first")
    } else if s.core.on_air {
        Some("Go off air first")
    } else if s.ui.data.unreadable.is_some() {
        Some("Reset your settings first")
    } else {
        None
    }
}

/// "Start new session" in the review.
pub fn commit_new_session(s: &mut AppState) {
    let blocked = new_session_blocker(s).is_some();
    let Some(n) = s.ui.data.new_session() else { return };
    if n.busy || (blocked && !n.recovered) {
        return;
    }
    n.busy = true;
    n.error = None;
    ask(s, DataRequest::CommitSession);
}

pub fn choose_translation(s: &mut AppState, code: TranslationCode) {
    let Some(Dialog::ChooseTranslation { import, .. }) = s.ui.data.dialog().cloned() else {
        return;
    };
    s.ui.data.close();
    if let Some(path) = import {
        import_file(s, path, Some(code));
        return;
    }
    dispatch(s, Action::TranslationSet(code), OperatorVia::Ui);
    ask(s, DataRequest::TranslationChosen);
    // Tell the services again even when the choice is what the desk already showed.
    apply(s, Input::Tick);
}

fn pick_file(tx: &mut Tx, name: &str, format: &str, ext: &str, then: impl FnOnce(&mut AppState, PathBuf) + 'static) {
    let options = FileDialogOptions {
        file_name: Some(format!("{name}.{ext}")),
        ..FileDialogOptions::default()
    }
    .filter(format, &[ext]);
    tx.save_file(options, move |s: &mut AppState, r, _: &mut Tx| match r {
        Ok(Some(path)) => then(s, path),
        Ok(None) => {}
        Err(e) => s.toast(format!("The file window did not open: {e}")),
    });
}

/// Saves the reviewed or captured session. Cancelling or failing never starts a new session.
pub fn save_session(tx: &mut Tx, file_name: &str, format: SessionFormat) {
    let label = match format {
        SessionFormat::Full => "Rhema session",
        SessionFormat::Text => "Text",
    };
    pick_file(tx, file_name, label, format.extension(), move |s, path| {
        ask(s, DataRequest::ExportSession { format, path });
    });
}

/// "Export what I can" on the unreadable-settings banner.
pub fn save_readable(tx: &mut Tx) {
    pick_file(tx, "Rhema settings (recovered)", "Rhema settings", "json", |s, path| {
        ask(s, DataRequest::ExportReadable(path));
    });
}

/// Settings › Export preferences.
pub fn save_preferences(tx: &mut Tx) {
    pick_file(tx, "Rhema settings", "Rhema settings", "json", |s, path| {
        ask(s, DataRequest::ExportPreferences(path));
    });
}

/// Settings › Export diagnostics.
pub fn save_diagnostics(tx: &mut Tx) {
    pick_file(tx, "Rhema diagnostics", "Text", "txt", |s, path| {
        ask(s, DataRequest::ExportDiagnostics(path));
    });
}

/// Settings › Import: a settings or themes file.
pub fn open_import(tx: &mut Tx) {
    let options = FileDialogOptions::default().filter("Rhema settings or themes", &["json"]);
    tx.open_file(options, |s: &mut AppState, r, _: &mut Tx| match r {
        Ok(Some(path)) => import_file(s, path, None),
        Ok(None) => {}
        Err(e) => s.toast(format!("The file window did not open: {e}")),
    });
}

pub fn import_file(s: &mut AppState, path: PathBuf, primary: Option<TranslationCode>) {
    let ready = ImportReady {
        stopped: !s.core.listening && s.core.run.is_none(),
        off_air: !s.core.on_air,
    };
    ask(s, DataRequest::ImportFile { path, primary, ready });
}

/// Settings › Remote control. Saved, and applied at once.
pub fn set_remote(s: &mut AppState, settings: RemoteSettings) {
    s.ui.data.remote = settings.clone();
    ask(s, DataRequest::Remote { settings, save: true });
}

/// Everything the data services report arrives here, on the UI thread.
pub fn receive(s: &mut AppState, ev: DataEvent, tx: &mut Tx) {
    match ev {
        DataEvent::Preferences(p) => {
            // Announced first: what the desk holds right after this input is what was saved.
            ask(s, DataRequest::PreferencesArrived);
            apply(s, Input::PreferencesLoaded(p));
            s.ui.data.loaded = true;
        }
        DataEvent::Outputs(o) => crate::outputs::load(s, o),
        DataEvent::OfferImport { has_key } => s.ui.data.open(Dialog::Import { has_key, move_key: false }),
        DataEvent::Imported { summary } => s.ui.data.open(Dialog::ImportSummary(summary)),
        DataEvent::ChooseTranslation { reason, import } => {
            s.ui.data.open(Dialog::ChooseTranslation { reason, import });
        }
        DataEvent::Recovered(counts) => s.ui.data.open(Dialog::Recovery(counts)),
        DataEvent::Restored { session, clock_ms } => {
            // Move the feed clock on by the session's age, so its times stay in the past.
            let jump = clock_ms.saturating_sub(s.now.0);
            s.ui.clock_offset = s.ui.clock_offset.plus(jump);
            s.now = s.now.plus(jump);
            apply(s, Input::SessionRestored(session));
            s.toast("Session restored. Nothing is on screen until you show it.");
        }
        DataEvent::Review { counts, recovered, changed } => s.ui.data.open(Dialog::NewSession(NewSession {
            counts,
            recovered,
            changed,
            saved: Vec::new(),
            error: None,
            busy: false,
        })),
        DataEvent::Captured { file_name } => save_session(tx, &file_name, SessionFormat::Full),
        DataEvent::Exported(format) => {
            if let Some(n) = s.ui.data.new_session()
                && !n.saved.contains(&format)
            {
                n.saved.push(format);
            }
            s.toast("Saved");
        }
        DataEvent::Committed { recovered } => committed(s, recovered),
        DataEvent::CommitFailed(why) => {
            if let Some(n) = s.ui.data.new_session() {
                n.busy = false;
                n.error = Some(why);
            }
        }
        DataEvent::SettingsUnreadable { dir } => s.ui.data.unreadable = Some(dir),
        DataEvent::SettingsReset => {
            s.ui.data.unreadable = None;
            s.toast("Settings reset. The old file was kept beside the new one.");
        }
        DataEvent::NotSaving(why) => s.ui.data.not_saving = why,
        DataEvent::Remote(settings) => {
            s.ui.data.remote = settings.clone();
            ask(s, DataRequest::Remote { settings, save: false });
        }
        DataEvent::RemoteState(state) => {
            if let RemoteState::Failed(why) = &state {
                s.toast(format!("Remote control is off: {why}"));
            }
            s.ui.data.remote_state = state;
        }
        DataEvent::Message(text) => s.toast(text),
    }
}

/// The old session is closed on disk; only now does the desk clear (STT-65).
fn committed(s: &mut AppState, recovered: bool) {
    s.ui.data.dialogs.retain(|d| !matches!(d, Dialog::NewSession(_) | Dialog::Recovery(_)));
    if recovered {
        return;
    }
    if dispatch(s, Action::SessionNew, OperatorVia::Ui) == Outcome::Applied {
        s.listening = crate::Listening::default();
        s.ui.results = None;
        s.toast("New session started");
    } else {
        ask(s, DataRequest::SessionKept);
    }
}

/// "today 09:02", "Sunday 09:02" within the week, else "Sunday 27 December 09:02".
pub fn when(started_ms: i64, now_ms: i64) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
        "November", "December",
    ];
    let (at, now) = (LocalTime::at(started_ms), LocalTime::at(now_ms));
    let day = |ms: i64, t: &LocalTime| (ms.div_euclid(1000) + i64::from(t.offset)).div_euclid(86_400);
    let (then, today) = (day(started_ms, &at), day(now_ms, &now));
    // 1 January 1970 was a Thursday.
    let weekday = DAYS[(then + 4).rem_euclid(7) as usize];
    let time = format!("{:02}:{:02}", at.hour, at.minute);
    match today - then {
        0 => format!("today {time}"),
        1..=6 => format!("{weekday} {time}"),
        _ => format!("{weekday} {} {} {time}", at.day, MONTHS[(at.month as usize - 1).min(11)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_questions_come_before_the_session_question() {
        let mut d = DataUi::default();
        d.open(Dialog::Recovery(SessionCounts::default()));
        d.open(Dialog::Import { has_key: true, move_key: false });
        assert!(matches!(d.dialog(), Some(Dialog::Import { .. })));
        d.close();
        d.open(Dialog::ChooseTranslation { reason: String::new(), import: None });
        d.open(Dialog::ImportSummary(Vec::new()));
        assert!(matches!(d.dialog(), Some(Dialog::ImportSummary(_))));
        d.close();
        assert!(matches!(d.dialog(), Some(Dialog::ChooseTranslation { .. })));
        d.close();
        assert!(matches!(d.dialog(), Some(Dialog::Recovery(_))));
    }

    #[test]
    fn session_times_read_like_a_calendar() {
        const DAY: i64 = 86_400_000;
        // Noon UTC on Sunday 27 December 2026; the weekday holds in every zone within 11 hours.
        let sunday = 1_798_372_800_000;
        assert!(when(sunday, sunday).starts_with("today "));
        assert!(when(sunday, sunday + 3 * DAY).starts_with("Sunday "));
        assert!(when(sunday, sunday + 30 * DAY).starts_with("Sunday 27 December "));
    }
}
