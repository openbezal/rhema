//! The thread that owns the profile and the journal.

use std::fs::{File, TryLockError};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use rhema_core::{OutputSettings, Preferences, TranslationCode};
use rhema_store::journal::JOURNAL_FILE;
use rhema_store::legacy::{self, LegacyFiles};
use rhema_store::profile::{self, OpenOutcome, PROFILE_FILE, Profile, ProfileError};
use rhema_store::sections::{self, OnboardingSection, Section, ThemesSection};
use rhema_ui::BibleView;
use rhema_ui::data::{DataEvent, DataRequest, RemoteSettings};
use serde_json::{Map, Value};

use super::files::{self, Imported};
use super::prefs::{self, Prefs};
use super::sessions::Sessions;
use super::{Config, Msg, old_app};
use crate::services::Emit;
use crate::services::themes::disk;

/// Changes made within this time are saved together (DATA-51).
const COALESCE: Duration = Duration::from_millis(500);
/// How often a failed write is tried again (STT-64).
const RETRY: Duration = Duration::from_secs(5);
const ELSEWHERE: &str = "Rhema is already open, so this window does not save anything.";

struct Actor {
    cfg: Config,
    installed: Vec<TranslationCode>,
    emit: Emit,
    /// `None` when the file is unreadable: nothing is written until the operator resets it.
    profile: Option<Profile>,
    /// Files of the previous app, while the operator decides about them.
    offered: Option<LegacyFiles>,
    /// The same, asked for again from Settings: this profile is already in use.
    offered_later: Option<LegacyFiles>,
    /// The operator has yet to pick a translation; what the desk shows is only a stand-in.
    choosing: bool,
    /// The saved translation has not arrived yet.
    waiting: bool,
    saved: Option<Prefs>,
    /// Loading changed something (a translation is gone): save what the desk settled on.
    save_first: bool,
    latest: Option<Prefs>,
    save_at: Option<Instant>,
    save_failed: bool,
    sessions: Sessions,
    /// The outputs as last changed on the desk, until they are written.
    outputs: Option<OutputSettings>,
}

pub fn run(cfg: Config, bible: Arc<dyn BibleView + Send + Sync>, emit: Emit, rx: &Receiver<Msg>) {
    let _lock = match lock(&cfg) {
        Ok(f) => f,
        Err(why) => {
            tracing::warn!(target: "rhema::persist", "not saving: {why}");
            cfg.themes.open_empty(&cfg.dir);
            return idle(&why, &emit, rx);
        }
    };
    let mut a = Actor {
        installed: if cfg.real_bible { bible.translations() } else { Vec::new() },
        sessions: Sessions::new(cfg.dir.join(JOURNAL_FILE), emit.clone()),
        cfg,
        emit,
        profile: None,
        offered: None,
        offered_later: None,
        choosing: false,
        waiting: false,
        saved: None,
        save_first: false,
        latest: None,
        save_at: None,
        save_failed: false,
        outputs: None,
    };
    let old_app = legacy::find(&a.cfg.old_app).is_some();
    (a.emit)(DataEvent::Folder {
        dir: a.cfg.dir.clone(),
        old_app,
    });
    a.open_profile();
    a.sessions.open();
    let mut retry_at = Instant::now() + RETRY;
    loop {
        let now = Instant::now();
        if a.save_at.is_some_and(|t| now >= t) {
            a.save();
        }
        if now >= retry_at {
            retry_at = now + RETRY;
            if a.sessions.needs_retry() {
                a.sessions.retry();
            }
        }
        let wake = a.save_at.map_or(retry_at, |t| t.min(retry_at));
        match rx.recv_timeout(wake.saturating_duration_since(Instant::now())) {
            Ok(Msg::Prefs(p)) => a.changed(p),
            Ok(Msg::Journal { rev, items }) => a.sessions.push(rev, items),
            Ok(Msg::Themes) => a.save(),
            Ok(Msg::Reset(rev)) => a.sessions.reset(rev),
            Ok(Msg::Request(r)) => {
                // More may have come in since Rhema was opened.
                if a.cfg.real_bible {
                    a.installed = bible.translations();
                }
                a.request(r);
            }
            Ok(Msg::Diagnostics { path, status }) => a.diagnostics(path, status),
            Ok(Msg::Quit(done)) => {
                a.save();
                a.sessions.quit();
                if let Some(p) = a.profile.take()
                    && let Err(e) = p.close()
                {
                    tracing::warn!(target: "rhema::persist", "the profile did not close: {e}");
                }
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                a.save();
                return;
            }
        }
    }
}

/// One Rhema at a time writes here: a second would close the first one's session.
fn lock(cfg: &Config) -> Result<File, String> {
    let open = || {
        std::fs::create_dir_all(&cfg.dir)?;
        File::options().create(true).truncate(false).write(true).open(cfg.dir.join("in-use.lock"))
    };
    let file = open().map_err(|e| format!("Nothing can be saved in {}: {e}", cfg.dir.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(ELSEWHERE.into()),
        // Some network folders have no locks; saving matters more.
        Err(TryLockError::Error(e)) => {
            tracing::warn!(target: "rhema::persist", "no lock on {}: {e}", cfg.dir.display());
            Ok(file)
        }
    }
}

fn idle(why: &str, emit: &Emit, rx: &Receiver<Msg>) {
    emit(DataEvent::NotSaving(Some(why.to_owned())));
    while let Ok(m) = rx.recv() {
        match m {
            Msg::Request(_) | Msg::Diagnostics { .. } => emit(DataEvent::Message(why.to_owned())),
            Msg::Quit(done) => {
                let _ = done.send(());
                return;
            }
            _ => {}
        }
    }
}

impl Actor {
    fn tell(&self, msg: impl Into<String>) {
        (self.emit)(DataEvent::Message(msg.into()));
    }

    fn profile_path(&self) -> PathBuf {
        self.cfg.dir.join(PROFILE_FILE)
    }

    fn open_profile(&mut self) {
        match Profile::open(&self.profile_path()) {
            OpenOutcome::Ready(p) | OpenOutcome::Created(p) => {
                // Revision 0 means no choice was ever saved, even if the app crashed at the question.
                if p.revision().is_ok_and(|r| r == 0) {
                    self.offered = legacy::find(&self.cfg.old_app);
                }
                self.profile = Some(p);
                match &self.offered {
                    Some(f) => {
                        (self.emit)(DataEvent::OfferImport {
                            has_key: has_key(f),
                            later: false,
                        });
                        self.cfg.themes.open_empty(&self.cfg.dir);
                    }
                    None => self.load(),
                }
            }
            OpenOutcome::Unreadable(u) => {
                tracing::error!(target: "rhema::persist", "settings unreadable: {}", u.reason);
                (self.emit)(DataEvent::SettingsUnreadable { dir: self.cfg.dir.clone() });
                (self.emit)(DataEvent::Preferences(Preferences::default()));
                self.cfg.themes.open_empty(&self.cfg.dir);
            }
        }
    }

    /// Hands the saved themes to the library, then their images and videos, which take longer.
    fn load_themes(&mut self) {
        let Some(p) = &self.profile else { return };
        let saved = p.read().map_err(|e| e.to_string()).and_then(|snap| {
            snap.typed::<ThemesSection>(Section::Themes)
                .map_err(|e| e.to_string())
        });
        let Ok(saved) = saved else {
            // `load` finds the same trouble and tells the operator.
            return self.cfg.themes.open_empty(&self.cfg.dir);
        };
        let (unreadable, images) = self.cfg.themes.fill(&self.cfg.dir, saved.custom);
        (self.emit)(DataEvent::Themes { unreadable });
        if images.is_empty() {
            return;
        }
        let (shelf, dir, emit) = (
            self.cfg.themes.clone(),
            self.cfg.dir.join(disk::IMAGES),
            self.emit.clone(),
        );
        let spawned = std::thread::Builder::new().name("theme-images".into()).spawn(move || {
            let missing = shelf.read_assets(&dir, &images);
            emit(DataEvent::Themes { unreadable });
            let words = match (missing.images, missing.videos) {
                (0, 0) => return,
                (1, 0) => "A theme's background image could not be read.".into(),
                (n, 0) => format!("{n} theme background images could not be read."),
                (0, 1) => "A theme's background video is missing or can't be played.".into(),
                (0, n) => format!("{n} theme background videos are missing or can't be played."),
                (a, b) => format!("{} theme backgrounds could not be read.", a + b),
            };
            tracing::warn!(target: "rhema::persist", "{} theme images and {} videos are missing or damaged", missing.images, missing.videos);
            emit(DataEvent::Message(words));
        });
        if let Err(e) = spawned {
            tracing::error!(target: "rhema::persist", "theme images not loaded: {e}");
        }
    }

    /// Writes the themes if they changed. A failure is tried again later.
    fn save_themes(&mut self) {
        let Some(p) = &mut self.profile else { return };
        let Some(unsaved) = self.cfg.themes.unsaved() else {
            return;
        };
        let written = self
            .cfg
            .themes
            .write_images(&self.cfg.dir.join(disk::IMAGES), &unsaved)
            .map_err(|e| e.to_string());
        let written = written.and_then(|()| {
            let snap = p.read().map_err(|e| e.to_string())?;
            let mut t: ThemesSection = snap.typed(Section::Themes).map_err(|e| e.to_string())?;
            t.custom = unsaved.entries;
            let map = sections::encode(Section::Themes, &t).map_err(|e| e.to_string())?;
            p.write(snap.revision, vec![(Section::Themes, map)])
                .map_err(|e| e.to_string())
        });
        if let Err(e) = &written {
            self.cfg.themes.not_saved();
            self.not_saved(e);
        }
    }

    /// Sends the saved preferences to the desk.
    fn load(&mut self) {
        // Before the preferences, which name the theme on the main output.
        self.load_themes();
        let Some(p) = &self.profile else { return };
        let installed = self.cfg.real_bible.then_some(&self.installed[..]);
        let loaded = p.read().map_err(|e| e.to_string()).and_then(|snap| {
            let network = snap.get(Section::Network).map(remote_from);
            let outputs = snap.get(Section::Outputs).and_then(outputs_from);
            prefs::load(&snap, installed).map(|l| (l, network, outputs)).map_err(|e| e.to_string())
        });
        match loaded {
            Ok((mut l, network, outputs)) => {
                if self.cfg.more_coming {
                    // Not a question yet: what was chosen may be here in a minute. Until then the
                    // choice stays saved as it is, and the desk shows what it has.
                    self.waiting = l.choose.take().is_some() || l.missing.take().is_some();
                }
                self.choosing = l.choose.is_some() || self.waiting;
                if let Some(o) = outputs {
                    (self.emit)(DataEvent::Outputs(o));
                }
                (self.emit)(DataEvent::Options(l.options));
                (self.emit)(DataEvent::Preferences(l.prefs));
                if let Some(n) = network {
                    (self.emit)(DataEvent::Remote(n));
                }
                if let Some(code) = l.missing {
                    self.save_first = true;
                    self.tell(format!("{code} is not installed, so there is no second translation."));
                }
                if let Some(reason) = l.choose {
                    (self.emit)(DataEvent::ChooseTranslation { reason, import: None });
                }
            }
            Err(e) => {
                tracing::error!(target: "rhema::persist", "settings unreadable: {e}");
                self.profile = None;
                (self.emit)(DataEvent::SettingsUnreadable { dir: self.cfg.dir.clone() });
                (self.emit)(DataEvent::Preferences(Preferences::default()));
            }
        }
    }

    /// Brings up the saved translation that could not be shown before. Nothing else is loaded again,
    /// and nobody is asked anything: this can be in the middle of a service.
    fn bibles_arrived(&mut self) {
        self.cfg.more_coming = false;
        if !std::mem::take(&mut self.waiting) {
            return;
        }
        self.choosing = false;
        let read = self.profile.as_ref().and_then(|p| p.read().ok());
        match read.map(|snap| prefs::load(&snap, Some(&self.installed))) {
            Some(Ok(l)) if l.choose.is_none() => {
                let (primary, secondary) = (l.prefs.primary, l.prefs.secondary);
                (self.emit)(DataEvent::Preferences(Preferences { primary, secondary, ..Default::default() }));
            }
            _ => self.tell("Your Bibles are here. Pick yours beside the verses."),
        }
    }

    fn changed(&mut self, p: Prefs) {
        // The first report after loading is what the desk starts with, not a change.
        if self.saved.is_none() && !std::mem::take(&mut self.save_first) {
            self.saved = Some(p.clone());
        }
        if self.saved.as_ref() == Some(&p) && self.outputs.is_none() {
            self.save_at = None;
        } else if self.save_at.is_none() {
            self.save_at = Some(Instant::now() + COALESCE);
        }
        self.latest = Some(p);
    }

    fn save(&mut self) {
        self.save_at = None;
        // Until the first question is answered the profile must stay untouched.
        if self.offered.is_some() {
            return;
        }
        self.save_themes();
        self.save_outputs();
        let (Some(profile), Some(new)) = (&mut self.profile, &self.latest) else {
            return;
        };
        if self.saved.as_ref() == Some(new) {
            return;
        }
        let translation = self.cfg.real_bible && !self.choosing;
        match prefs::save(profile, self.saved.as_ref(), new, translation) {
            Ok(_) => {
                self.saved = Some(new.clone());
                self.save_failed = false;
            }
            Err(e) => self.not_saved(&e),
        }
    }

    fn save_outputs(&mut self) {
        let (Some(profile), Some(new)) = (&mut self.profile, &self.outputs) else { return };
        let written = profile.read().and_then(|snap| {
            let mut map = snap.get(Section::Outputs).cloned().unwrap_or_default();
            map.extend(sections::encode(Section::Outputs, new)?);
            profile.write(snap.revision, vec![(Section::Outputs, map)])
        });
        match written {
            Ok(_) => {
                self.outputs = None;
                self.save_failed = false;
            }
            Err(e) => self.not_saved(&e),
        }
    }

    fn not_saved(&mut self, e: &dyn std::fmt::Display) {
        tracing::error!(target: "rhema::persist", "settings not saved: {e}");
        if !std::mem::replace(&mut self.save_failed, true) {
            self.tell(format!("Your settings could not be saved: {e}"));
        }
        self.save_at = Some(Instant::now() + RETRY);
    }

    fn request(&mut self, r: DataRequest) {
        match r {
            DataRequest::BiblesArrived => self.bibles_arrived(),
            DataRequest::TranslationChosen => {
                self.choosing = false;
                if let (Some(p), Some(new)) = (&mut self.profile, &self.latest) {
                    match prefs::save(p, None, new, self.cfg.real_bible) {
                        Ok(_) => self.saved = Some(new.clone()),
                        Err(e) => self.not_saved(&e),
                    }
                }
            }
            DataRequest::ImportOldApp { move_key } => self.import_old(move_key),
            DataRequest::StartFresh if self.offered_later.take().is_some() => {}
            DataRequest::OfferOldApp { ready } => match legacy::find(&self.cfg.old_app) {
                _ if !ready.stopped => self.tell("Stop listening first"),
                _ if !ready.off_air => self.tell("Go off air first"),
                Some(f) if self.profile.is_some() => {
                    (self.emit)(DataEvent::OfferImport {
                        has_key: has_key(&f),
                        later: true,
                    });
                    self.offered_later = Some(f);
                }
                Some(_) => self.tell("Reset your settings first"),
                None => self.tell("The previous Rhema's settings are not on this computer"),
            },
            DataRequest::StartFresh => {
                self.offered = None;
                self.mark_begun();
                self.save_themes();
                self.load();
            }
            DataRequest::ContinueSession => self.sessions.resume(),
            DataRequest::ReviewRecovered | DataRequest::ReviewSession => self.sessions.review(false),
            DataRequest::CaptureSession => self.sessions.capture(),
            DataRequest::ExportSession { format, path } => self.sessions.export(format, &path),
            DataRequest::CommitSession => self.sessions.commit(),
            DataRequest::SessionKept => self.sessions.kept(),
            DataRequest::ExportReadable(path) => {
                let primary = self.latest.as_ref().map(|p| &p.primary);
                let r = files::export_readable(&self.profile_path(), primary, &path);
                self.report_file("Settings saved to a file", r);
            }
            DataRequest::ResetProfile => self.reset(),
            DataRequest::ExportPreferences(path) => {
                self.save();
                let r = match &self.profile {
                    Some(p) => files::export_preferences(p, self.latest.as_ref().map(|p| &p.primary), &path),
                    None => Err("your settings could not be read".into()),
                };
                self.report_file("Settings saved to a file", r);
            }
            DataRequest::ImportFile { path, primary, ready } => {
                self.save();
                let r = match &mut self.profile {
                    Some(p) => files::import(p, &path, &self.installed, primary, ready),
                    None => Err("your settings could not be read".into()),
                };
                match r {
                    Ok(Imported::Preferences) => {
                        self.saved = None;
                        self.load();
                        self.tell("Settings imported");
                    }
                    Ok(Imported::Themes(n)) => {
                        self.load_themes();
                        self.tell(if n == 1 {
                            "1 theme imported".into()
                        } else {
                            format!("{n} themes imported")
                        });
                    }
                    Ok(Imported::NeedsPrimary(code)) => (self.emit)(DataEvent::ChooseTranslation {
                        reason: format!("The file uses {code}, which is not installed. Pick one to use instead."),
                        import: Some(path),
                    }),
                    Err(e) => self.tell(format!("Nothing was imported: {e}")),
                }
            }
            DataRequest::Remote { settings, .. } => self.save_remote(&settings),
            DataRequest::Outputs(o) => {
                self.outputs = Some(o);
                self.save_at.get_or_insert(Instant::now() + COALESCE);
            }
            // Handled before they get here.
            DataRequest::PreferencesArrived
            | DataRequest::ExportDiagnostics(_)
            | DataRequest::NewRemoteCode
            | DataRequest::Options { .. }
            | DataRequest::Key(_)
            | DataRequest::Microphones
            | DataRequest::TestMicrophone(_) => {}
        }
    }

    fn report_file(&self, done: &str, r: Result<(), String>) {
        self.tell(match r {
            Ok(()) => done.to_owned(),
            Err(e) => format!("The file was not saved: {e}"),
        });
    }

    /// The same import into a profile that is in use. It runs on a new profile beside this one, and
    /// what comes out replaces the settings here in one step.
    fn import_old_later(&mut self, files: &LegacyFiles, move_key: bool) {
        let Some(profile) = &mut self.profile else {
            return;
        };
        let path = self.cfg.dir.join("import.sqlite3");
        let mics = (self.cfg.microphones)();
        let images = self.cfg.dir.join(disk::IMAGES);
        let here = old_app::Here { installed: &self.installed, more_coming: self.cfg.more_coming, microphones: &mics, images: &images };
        remove_profile(&path);
        let done = match Profile::open(&path) {
            OpenOutcome::Ready(mut side) | OpenOutcome::Created(mut side) => old_app::import(
                files,
                &mut side,
                &here,
                &self.cfg.keys.store,
                move_key,
            )
            .map_err(|e| e.to_string())
            .and_then(|lines| Ok((lines, side.read().map_err(|e| e.to_string())?))),
            OpenOutcome::Unreadable(u) => Err(u.reason.to_string()),
        };
        remove_profile(&path);
        let done = done.and_then(|(lines, from)| {
            let rev = profile.revision().map_err(|e| e.to_string())?;
            let mut changes: Vec<_> = [Section::Settings, Section::Bible]
                .into_iter()
                .filter_map(|s| Some((s, from.get(s)?.clone())))
                .collect();
            // Themes are added to the ones here, once each however often this is done.
            let old: ThemesSection = from.typed(Section::Themes).map_err(|e| e.to_string())?;
            let snap = profile.read().map_err(|e| e.to_string())?;
            let mut themes: ThemesSection = snap.typed(Section::Themes).map_err(|e| e.to_string())?;
            for t in old.custom {
                if themes.custom.iter().all(|o| o.get("id") != t.get("id")) && themes.custom.len() < sections::MAX_THEMES {
                    themes.custom.push(t);
                }
            }
            changes.push((Section::Themes, sections::encode(Section::Themes, &themes).map_err(|e| e.to_string())?));
            profile.write(rev, changes).map_err(|e| e.to_string())?;
            Ok(lines)
        });
        match done {
            Ok(summary) => {
                (self.emit)(DataEvent::Imported { summary });
                self.reload();
            }
            Err(e) => {
                tracing::error!(target: "rhema::persist", "import failed: {e}");
                self.tell(format!("The import did not work: {e}"));
            }
        }
    }

    /// Loads what was just written, forgetting changes that were waiting to go over it.
    fn reload(&mut self) {
        (self.saved, self.latest, self.save_at) = (None, None, None);
        self.load();
    }

    fn import_old(&mut self, move_key: bool) {
        if let Some(files) = self.offered_later.take() {
            self.save();
            return self.import_old_later(&files, move_key);
        }
        let (Some(files), Some(profile)) = (&self.offered, &mut self.profile) else {
            return;
        };
        let mics = (self.cfg.microphones)();
        let images = self.cfg.dir.join(disk::IMAGES);
        let here = old_app::Here { installed: &self.installed, more_coming: self.cfg.more_coming, microphones: &mics, images: &images };
        match old_app::import(
            files,
            profile,
            &here,
            &self.cfg.keys.store,
            move_key,
        ) {
            Ok(summary) => {
                self.offered = None;
                self.save_themes();
                (self.emit)(DataEvent::Imported { summary });
                self.load();
            }
            Err(e) => {
                tracing::error!(target: "rhema::persist", "import failed: {e}");
                let has_key = has_key(files);
                self.tell(format!("The import did not work: {e}"));
                (self.emit)(DataEvent::OfferImport {
                    has_key,
                    later: false,
                });
            }
        }
    }

    /// Records that the operator has started with this profile, so the import is not offered again.
    fn mark_begun(&mut self) {
        let Some(p) = &mut self.profile else { return };
        let write = sections::encode(Section::Onboarding, &OnboardingSection::default())
            .map_err(ProfileError::from)
            .and_then(|m| p.write(p.revision()?, vec![(Section::Onboarding, m)]));
        if let Err(e) = write {
            self.not_saved(&e);
        }
    }

    /// "Reset settings": the unreadable file is renamed, never deleted, and a new one takes over from
    /// what is on the desk.
    fn reset(&mut self) {
        // Outputs stay, with a change made just now.
        self.save_outputs();
        if let Some(p) = &mut self.profile {
            // Readable: empty sections mean the defaults. Themes, translations and outputs stay.
            let empty = [Section::Settings, Section::Network]
                .map(|s| (s, Map::new()))
                .to_vec();
            match p.revision().and_then(|rev| p.write(rev, empty)) {
                Ok(_) => {
                    self.reload();
                    (self.emit)(DataEvent::SettingsReset);
                }
                Err(e) => self.tell(format!("The settings could not be reset: {e}")),
            }
            return;
        }
        let path = self.profile_path();
        let stamp = rhema_store::clock::rfc3339(SystemTime::now()).replace([':', '.'], "-");
        if let Err(e) = profile::set_aside(&path, &stamp) {
            self.tell(format!("The settings could not be reset: {e}"));
            return;
        }
        match Profile::open(&path) {
            OpenOutcome::Ready(p) | OpenOutcome::Created(p) => {
                self.profile = Some(p);
                self.mark_begun();
                self.saved = None;
                if let (Some(p), Some(new)) = (&mut self.profile, &self.latest) {
                    match prefs::save(p, None, new, self.cfg.real_bible) {
                        Ok(_) => self.saved = Some(new.clone()),
                        Err(e) => self.not_saved(&e),
                    }
                }
                self.save_themes();
                self.save_outputs();
                (self.emit)(DataEvent::SettingsReset);
            }
            OpenOutcome::Unreadable(u) => self.tell(format!("The settings could not be reset: {}", u.reason)),
        }
    }

    fn save_remote(&mut self, s: &RemoteSettings) {
        let Some(p) = &mut self.profile else { return };
        let r = p.read().and_then(|snap| {
            let mut map = snap.get(Section::Network).cloned().unwrap_or_default();
            remote_into(s, &mut map);
            p.write(snap.revision, vec![(Section::Network, map)])
        });
        if let Err(e) = r {
            tracing::error!(target: "rhema::persist", "remote control settings not saved: {e}");
            self.tell(format!("Your settings could not be saved: {e}"));
        }
    }

    fn diagnostics(&self, path: PathBuf, status: Value) {
        let mut out = vec![("status".to_owned(), status)];
        if let Some(Ok(snap)) = self.profile.as_ref().map(Profile::read) {
            out.extend(snap.sections.into_iter().map(|(s, mut m)| {
                // Names people gave their microphones help nobody with a problem.
                m.remove("device");
                (format!("settings/{s}"), Value::Object(m))
            }));
        }
        files::export_diagnostics(path, self.cfg.logs.clone(), self.cfg.keys.clone(), out, self.emit.clone());
    }
}

/// Settings that cannot be read are left alone, and the outputs start from the default.
fn outputs_from(m: &Map<String, Value>) -> Option<OutputSettings> {
    sections::decode(Section::Outputs, m).inspect_err(|e| tracing::warn!(target: "rhema::persist", "outputs not loaded: {e}")).ok()
}

fn remove_profile(path: &std::path::Path) {
    for end in ["", "-wal", "-shm", "-journal"] {
        let mut file = path.as_os_str().to_owned();
        file.push(end);
        let _ = std::fs::remove_file(file);
    }
}

fn has_key(f: &LegacyFiles) -> bool {
    match &f.settings {
        legacy::LegacyFile::Parsed(m) => {
            m.get("deepgramApiKey").and_then(Value::as_str).is_some_and(|k| !k.trim().is_empty())
        }
        _ => false,
    }
}

/// Anything missing or odd falls back to the safe default: off, this computer only.
fn remote_from(m: &Map<String, Value>) -> RemoteSettings {
    let d = RemoteSettings::default();
    let on = |k: &str| m.get(k).and_then(Value::as_bool);
    let flag = |k: &str| on(k).unwrap_or(false);
    let port = |k: &str, or: u16| {
        m.get(k)
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(or)
    };
    let from = m.get("osc_allowlist").and_then(Value::as_array);
    RemoteSettings {
        // One switch covered both before each had its own.
        http: on("http_enabled").unwrap_or(flag("remote_enabled")),
        osc: on("osc_enabled").unwrap_or(flag("remote_enabled")),
        other_devices: flag("allow_other_devices"),
        http_port: port("http_port", d.http_port),
        osc_port: port("osc_port", d.osc_port),
        osc_from: from.into_iter().flatten().filter_map(|v| v.as_str()?.parse().ok()).collect(),
    }
}

fn remote_into(s: &RemoteSettings, m: &mut Map<String, Value>) {
    m.remove("remote_enabled");
    m.insert("http_enabled".into(), s.http.into());
    m.insert("osc_enabled".into(), s.osc.into());
    m.insert("allow_other_devices".into(), s.other_devices.into());
    m.insert("http_port".into(), s.http_port.into());
    m.insert("osc_port".into(), s.osc_port.into());
    m.insert("osc_allowlist".into(), s.osc_from.iter().map(ToString::to_string).collect::<Vec<_>>().into());
}
