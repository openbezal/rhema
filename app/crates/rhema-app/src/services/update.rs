//! Keeps Rhema itself up to date (09-platform-release \u{a7}5) with Rune's updater, which checks the
//! signature of what it gets, swaps the app in one step, and goes back when the new one won't open.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rhema_ui::AppState;
use rhema_ui::update::{Stage, UpdateRequest, receive};
use rune::{AppHandle, QuitReason};
use rune_update::apply::{ApplyHostConfig, run_if_asked_with};
use rune_update::config::UpdaterConfig;
use rune_update::feed::StaticJsonFeed;
use rune_update::hooks::UpdateHooks;
use rune_update::machine::View;
use rune_update::platform::PlatformBuilder;
use rune_update::service::{Answer, QuitDecision, QuitRequester, UpdaterService};
use rune_update::trust::{MacTeamPolicy, TrustPolicy};

/// The app's own name to the system: not that of its data folders.
const BUNDLE_ID: &str = "com.openbezal.rhema";
const NAME: &str = "Rhema";
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const FAILED: &str = "Rhema could not be updated. This version still works.";
const UNREACHED: &str = "The new version could not be looked for. Check the internet.";
const NONE_YET: &str = "No new version has been published yet.";
const UNREADABLE: &str = "The new version could not be looked for. Try again later.";

/// First thing in `main`: Rhema is also the program that swaps itself for the new one.
pub fn swap_if_asked() {
    // The updater opens a version it just fetched once, to have it ready. That one must not become
    // a second Rhema beside the one in use.
    if std::env::args().nth(1).is_some_and(|a| a == "--stage-warm") {
        std::process::exit(0);
    }
    // On Linux it asks the version it fetched who it is, before it puts it in place.
    if std::env::args().nth(1).is_some_and(|a| a == "--version") {
        println!("{}", banner());
        std::process::exit(0);
    }
    run_if_asked_with(ApplyHostConfig::new(|| None));
}

/// In the words the updater expects.
fn banner() -> String {
    let c = UpdaterConfig::new(NAME, env!("CARGO_PKG_VERSION"));
    format!("{} {} ({})", c.app_slug, c.current_version, c.build_channel.as_str())
}

/// What this Rhema was built to trust.
pub struct Config {
    notice: String,
    key: [u8; 32],
    team: Option<String>,
    folder: PathBuf,
}

impl Config {
    /// `None` when it was built without the address of the newest version's notice or without a key: it then never updates itself.
    pub fn built_in(folder: PathBuf) -> Option<Self> {
        Self::from(option_env!("RHEMA_UPDATES")?, option_env!("RHEMA_UPDATE_KEY")?, option_env!("RHEMA_APPLE_TEAM"), folder)
    }

    fn from(notice: &str, key: &str, team: Option<&str>, folder: PathBuf) -> Option<Self> {
        use base64::Engine;
        let key = base64::engine::general_purpose::STANDARD.decode(key.trim()).ok()?.try_into().ok()?;
        let team = team.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
        Some(Self { notice: notice.trim().to_owned(), key, team, folder })
    }

    fn updater(&self) -> UpdaterConfig {
        let mut c = UpdaterConfig::new(NAME, env!("CARGO_PKG_VERSION"));
        c.bundle_id = BUNDLE_ID.into();
        c.check_interval = EVERY;
        c.ready_refresh_interval = Some(EVERY);
        c.updates_dir = Some(self.folder.clone());
        c.manifest_timeout = Some(Duration::from_secs(15));
        c.download_idle_timeout = Some(Duration::from_secs(60));
        c.resume_downloads = true;
        c.trust = TrustPolicy {
            ed25519_public_keys: vec![self.key],
            enforce_monotonic_sequence: true,
            mac_team: self.team.clone().map_or(MacTeamPolicy::Disabled, MacTeamPolicy::TeamId),
            ..TrustPolicy::default()
        };
        c
    }
}

struct Log;

impl UpdateHooks for Log {
    fn on_log(&self, is_error: bool, msg: &str) {
        if is_error {
            tracing::warn!(target: "update", "{msg}");
        } else {
            tracing::info!(target: "update", "{msg}");
        }
    }
}

enum Job {
    Ask(UpdateRequest),
    /// The updater has news.
    Wake,
}

/// The desk's end.
pub struct Update(flume::Sender<Job>);

impl Update {
    pub fn start(cfg: Config, app: AppHandle<AppState>) -> std::io::Result<Self> {
        let (tx, jobs) = flume::unbounded();
        let wake = tx.clone();
        std::thread::Builder::new().name("rhema-update".into()).spawn(move || run(&cfg, &app, &wake, &jobs))?;
        Ok(Self(tx))
    }

    pub fn ask(&self, r: UpdateRequest) {
        let _ = self.0.send(Job::Ask(r));
    }
}

fn run(cfg: &Config, app: &AppHandle<AppState>, wake: &flume::Sender<Job>, jobs: &flume::Receiver<Job>) {
    let updater = cfg.updater();
    let (feed, for_build) = (Arc::new(StaticJsonFeed::new(cfg.notice.clone()).with_expected_identity("rhema", "desktop", "stable")), updater.clone());
    let make = Box::new(move || {
        let exe = std::env::current_exe().ok()?;
        PlatformBuilder::new(exe, for_build).feed(feed).hooks(Arc::new(Log)).build()
    });
    let (desk, again) = (app.clone(), wake.clone());
    let may_quit: QuitRequester = Arc::new(move |_, answer| {
        let again = again.clone();
        desk.request_quit_then(QuitReason::Update, move |yes| {
            answer(if yes { QuitDecision::Approved } else { QuitDecision::Cancelled });
            let _ = again.send(Job::Wake);
        });
    });
    let again = wake.clone();
    let waker: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = again.send(Job::Wake);
    });
    let mut service = UpdaterService::start(&updater, make, None, Some(Arc::new(Log)), Some(may_quit), Some(waker));
    let mut told = Stage::Off;
    let mut installing = None;
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Ask(UpdateRequest::Look) => {
                service.check();
            }
            Job::Ask(UpdateRequest::Install) => installing = Some(service.install()),
            Job::Ask(UpdateRequest::Quiet(on)) => service.set_auto_check_enabled(!on),
            Job::Wake => {}
        }
        service.poll();
        if service.take_handoff_quit() {
            // The program that swaps them is waiting for this one to go.
            tracing::info!(target: "update", "closing for the new version");
            return app.quit();
        }
        let mut stage = stage(&service);
        if let Some(Answer::Installed(Err(why))) = installing.and_then(|t| service.take_answer(t)) {
            installing = None;
            tracing::warn!(target: "update", "not installed: {why}");
            app.cancel_quit();
            stage = Stage::Failed(FAILED.into());
        }
        if stage != told {
            told = stage.clone();
            app.update(move |s, _| receive(s, stage));
        }
    }
}

fn stage(service: &UpdaterService) -> Stage {
    let now = service.snapshot();
    let (have, all) = now.progress.map_or((0, 0), |p| (p.downloaded, p.total));
    match &now.state {
        View::Starting | View::Disabled => Stage::Off,
        View::Idle => Stage::Rest,
        View::Checking => Stage::Looking,
        View::UpToDate => Stage::Latest,
        View::Downloading(v) => Stage::Getting { version: v.clone(), have, all },
        View::Ready(v) | View::Installed(v) => Stage::Ready(v.clone()),
        View::Installing(_) => Stage::Restarting,
        View::DownloadRequired(v) => Stage::ByHand(v.clone()),
        View::Error(why) => {
            tracing::warn!(target: "update", "{why}");
            Stage::Failed(wording(&why.to_string()).into())
        }
    }
}

/// An answer that is no use still came over the internet, so that is not to blame.
fn wording(why: &str) -> &'static str {
    match why.split_once("HTTP status ") {
        Some((_, code)) if code.starts_with("404") => NONE_YET,
        Some(_) => UNREADABLE,
        None => UNREACHED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    #[test]
    fn the_internet_is_blamed_only_when_nothing_answered() {
        assert_eq!(wording("manifest fetch failed with HTTP status 404"), NONE_YET);
        assert_eq!(wording("manifest fetch failed with HTTP status 503"), UNREADABLE);
        assert_eq!(wording("dns error"), UNREACHED);
    }

    #[test]
    fn says_its_version_the_way_the_updater_reads_it() {
        assert_eq!(banner(), concat!("rhema ", env!("CARGO_PKG_VERSION"), " (stable)"));
    }

    #[test]
    fn trusts_only_what_is_signed() {
        let c = Config::from("https://files.example/latest.json ", KEY, Some(" "), PathBuf::new()).unwrap();
        assert_eq!(c.notice, "https://files.example/latest.json");
        let u = c.updater();
        assert!(u.validate().is_ok());
        assert_eq!(u.trust.signature_mode, rune_update::trust::SignatureMode::Required);
        assert!(u.trust.enforce_monotonic_sequence, "an older version can't be offered as new");
        assert!(!u.auto_install_on_ready && !u.install_on_quit, "only the operator puts it in place");
        assert!(Config::from("https://files.example", "short", None, PathBuf::new()).is_none());
        let signed = Config::from("https://files.example", KEY, Some("ABCDE12345"), PathBuf::new()).unwrap();
        assert_eq!(signed.updater().trust.mac_team, MacTeamPolicy::TeamId("ABCDE12345".into()));
    }
}
