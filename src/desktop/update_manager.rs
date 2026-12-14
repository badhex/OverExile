//! Native update scheduling and relaunch policy shared by both desktop hosts.
#[cfg(target_os = "linux")]
pub(super) mod flatpak;

use anyhow::Result;
use overexile::locale::Locale;
use overexile::update::{
    self, latest, ManagedInstall, Platform, PreparedUpdate, ReleaseCheck, StartupAck,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const PREFERENCE_FILE: &str = "automatic-updates.json";
const NOTICE_FILE: &str = "update-result.json";
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
pub(super) const RELEASES_URL: &str = "https://github.com/badhex/OverExile/releases";

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Activity {
    pub game_screen_open: bool,
    pub overlay_visible: bool,
    pub planner_only: bool,
    pub authenticating: bool,
    pub native_dialog: bool,
    pub locked: bool,
    pub paused: bool,
    pub unsaved_build: bool,
}

fn restart_allowed(explicit: bool, automatic: bool, activity: Activity) -> bool {
    !activity.authenticating
        && !activity.native_dialog
        && !activity.locked
        && (explicit
            || (automatic
                && !activity.game_screen_open
                && !activity.overlay_visible
                && !activity.planner_only
                && !activity.unsaved_build))
}

// A one-time capability is issued only for a verified, locally staged
// release. The website cannot supply paths, release metadata, or commands.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct UpdateOffer {
    pub version: String,
    pub token: String,
}

fn toolbar_request_allowed(offer: Option<&UpdateOffer>, token: &str, activity: Activity) -> bool {
    activity.overlay_visible
        && restart_allowed(true, false, activity)
        && offer.is_some_and(|offer| offer.token == token)
}

pub(super) fn update_button_script(offer: Option<&UpdateOffer>) -> String {
    if let Some(offer) = offer {
        format!(
            "window.__overexile?.setUpdateReady?.({},{})",
            serde_json::to_string(&offer.version).unwrap_or_default(),
            serde_json::to_string(&offer.token).unwrap_or_default()
        )
    } else {
        "window.__overexile?.setUpdateReady?.(null,null)".into()
    }
}

fn check_due(automatic: bool, busy: bool, prepared: bool, now: Instant, next: Instant) -> bool {
    automatic && !busy && !prepared && now >= next
}

pub(super) fn relaunch_args(args: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            // One-time import or diagnostic options must never be replayed.
            "--import-builds" | "--capture" | "--planner-realm" => {
                args.next();
            }
            "--reimport" | "--inspect" | "--help" | "-h" | "--version" | "-V"
            | "--start-paused" => {}
            // Keep path values intact, even if a filename looks like a flag.
            "--firefox-profile" | "--build-planner" | "--guide-character" | "--tree-data"
            | "--poe1-tree-data" | "--data-dir" | "--backend" => {
                result.push(arg.clone());
                if let Some(value) = args.next() {
                    result.push(value.clone());
                }
            }
            _ => result.push(arg.clone()),
        }
    }
    result
}

#[derive(Serialize, Deserialize)]
struct Preference {
    automatic: bool,
}

fn read_preference(dir: &Path) -> bool {
    let file = match File::open(dir.join(PREFERENCE_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    let mut data = Vec::new();
    if file.take(4097).read_to_end(&mut data).is_err() || data.len() > 4096 {
        return false;
    }
    serde_json::from_slice::<Preference>(&data)
        .map(|value| value.automatic)
        .unwrap_or(false)
}

fn write_preference(dir: &Path, automatic: bool) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temp, &Preference { automatic })?;
    temp.write_all(b"\n")?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join(PREFERENCE_FILE))?;
    Ok(())
}

enum ReadyUpdate {
    Portable(PreparedUpdate),
    #[cfg(target_os = "linux")]
    Flatpak(String),
}

impl ReadyUpdate {
    fn version(&self) -> &str {
        match self {
            Self::Portable(update) => update.version(),
            #[cfg(target_os = "linux")]
            Self::Flatpak(version) => version,
        }
    }
}

enum Outcome {
    Current,
    Unavailable,
    Manual(String),
    Prepared(ReadyUpdate),
}

enum WorkerEvent {
    Downloading(String),
    Finished(Result<Outcome>),
}

#[derive(Deserialize)]
struct UpdateNotice {
    message: String,
    success: bool,
}

fn take_notice(dir: &Path) -> Option<UpdateNotice> {
    let path = dir.join(NOTICE_FILE);
    let file = File::open(&path).ok()?;
    let mut data = Vec::new();
    file.take(4097).read_to_end(&mut data).ok()?;
    if data.len() > 4096 {
        return None;
    }
    let notice = serde_json::from_slice::<UpdateNotice>(&data).ok()?;
    let _ = fs::remove_file(path);
    Some(notice)
}

/// Keep the message and its argument separate so an existing status can
/// immediately follow the planner language when the tray is next refreshed.
enum Status {
    Label(&'static str),
    Version(&'static str, String),
    Detail(&'static str, String),
}

impl From<&'static str> for Status {
    fn from(label: &'static str) -> Self {
        Self::Label(label)
    }
}

impl Status {
    fn text(&self, locale: Locale) -> String {
        match self {
            Self::Label(label) => locale.text(label).to_owned(),
            Self::Version(label, version) => locale.text(label).replace("{version}", version),
            Self::Detail(label, detail) => {
                locale.text(label).replace("{detail}", locale.text(detail))
            }
        }
    }
}

fn notice_status(notice: UpdateNotice) -> Status {
    eprintln!("Previous update: {}", notice.message);
    let detail: String = notice.message.chars().take(100).collect();
    // Both previously released and current update workers write this notice.
    if notice.success {
        if let Some(version) = detail
            .strip_prefix("Installed OverExile ")
            .and_then(|s| s.strip_suffix('.'))
        {
            return Status::Version("Updated · Installed OverExile {version}.", version.into());
        }
    }
    Status::Detail(
        if notice.success {
            "Updated · {detail}"
        } else {
            "Update failed · {detail}"
        },
        detail,
    )
}

fn short_error(error: &anyhow::Error) -> String {
    let message = error.to_string();
    let mut short: String = message.chars().take(115).collect();
    if short.len() < message.len() {
        short.push('…');
    }
    short
}

/// Network and archive work runs on a bounded, single background job.
/// The controller only polls messages; it owns all shutdown decisions.
pub(super) struct UpdateManager {
    dir: PathBuf,
    platform: Option<Platform>,
    install: Option<ManagedInstall>,
    flatpak: bool,
    // Keep the install shared lock for this controller's complete lifetime.
    _run_lock: Option<File>,
    automatic: bool,
    disabled_for_run: bool,
    next_check: Instant,
    next_notice: Instant,
    receiver: Option<mpsc::Receiver<WorkerEvent>>,
    prepared: Option<ReadyUpdate>,
    offer: Option<UpdateOffer>,
    status: Status,
}

impl UpdateManager {
    pub(super) fn new(dir: &Path, disabled_for_run: bool) -> Result<Self> {
        let mut status = Status::Label(concat!("OverExile ", env!("CARGO_PKG_VERSION")));
        let mut install = None;
        let mut run_lock = None;
        let sandboxed = super::flatpak_install();
        #[cfg(target_os = "linux")]
        let flatpak = sandboxed && flatpak::is_stable_install(Path::new("/.flatpak-info"));
        #[cfg(not(target_os = "linux"))]
        let flatpak = false;
        let detected = if sandboxed {
            Ok(None)
        } else {
            std::env::current_exe()
                .map_err(anyhow::Error::from)
                .and_then(|exe| ManagedInstall::detect(&exe, env!("CARGO_PKG_VERSION")))
        };
        match detected {
            Ok(Some(managed)) => match managed.try_run_lock() {
                Ok(lock) => {
                    run_lock = Some(lock);
                    install = Some(managed);
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    anyhow::bail!(
                        "An OverExile update is in progress. Start the app after it finishes."
                    );
                }
                Err(error) => {
                    eprintln!("Automatic installation unavailable: {error}");
                    status = "Install folder is not writable · manual updates".into();
                }
            },
            Ok(None) if flatpak => {}
            Ok(None) => status = "Development build · manual release downloads".into(),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::WouldBlock) =>
            {
                anyhow::bail!(
                    "An OverExile update is in progress. Start the app after it finishes."
                );
            }
            Err(error) => {
                eprintln!("Automatic installation unavailable: {error:#}");
                status = Status::Detail("Manual updates · {detail}", short_error(&error));
            }
        }
        let automatic = read_preference(dir);
        let skip_once = std::env::var_os("OVEREXILE_SKIP_AUTO_UPDATE").is_some();
        // A worker's one-time retry suppression must not propagate to a
        // later user-triggered update or another process we launch.
        std::env::remove_var("OVEREXILE_SKIP_AUTO_UPDATE");
        if let Some(notice) = take_notice(dir) {
            status = notice_status(notice);
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            platform: Platform::current(),
            install,
            flatpak,
            _run_lock: run_lock,
            automatic,
            disabled_for_run,
            next_check: Instant::now()
                + if skip_once {
                    CHECK_INTERVAL
                } else {
                    Duration::ZERO
                },
            next_notice: Instant::now(),
            receiver: None,
            prepared: None,
            offer: None,
            status,
        })
    }

    pub(super) fn native_ready(&self, ack: &mut Option<StartupAck>) {
        // Publish after native initialization, before the worker reports a successful update.
        // Keeping the shared install lock here pins the bundle being recorded.
        if let Some(install) = &self.install {
            if let Err(error) = latest::remember(install) {
                eprintln!("Cannot remember this OverExile installation: {error:#}");
            }
        }
        if let Some(ack) = ack.take() {
            if let Err(error) = ack.acknowledge() {
                eprintln!("Cannot acknowledge update startup: {error:#}");
            }
        }
    }

    pub(super) fn automatic_supported(&self) -> bool {
        (self.install.is_some() || self.flatpak) && !self.disabled_for_run
    }
    pub(super) fn automatic(&self) -> bool {
        self.automatic_supported() && self.automatic
    }
    pub(super) fn status(&self, locale: Locale) -> String {
        self.status.text(locale)
    }
    pub(super) fn can_check(&self) -> bool {
        self.platform.is_some() && self.receiver.is_none() && self.prepared.is_none()
    }
    pub(super) fn can_install(&self, activity: Activity) -> bool {
        self.prepared.is_some() && restart_allowed(true, false, activity)
    }
    pub(super) fn is_ready(&self) -> bool {
        self.prepared.is_some()
    }
    pub(super) fn toolbar_offer(&self, activity: Activity) -> Option<UpdateOffer> {
        self.can_install(activity)
            .then(|| self.offer.clone())
            .flatten()
    }
    pub(super) fn rotate_toolbar_offer(&mut self) {
        self.offer = self.prepared.as_ref().and_then(|prepared| {
            super::private_channel().ok().map(|token| UpdateOffer {
                version: prepared.version().to_owned(),
                token,
            })
        });
    }

    pub(super) fn toggle_automatic(&mut self) {
        if !self.automatic_supported() {
            return;
        }
        self.automatic = !self.automatic;
        if let Err(error) = write_preference(&self.dir, self.automatic) {
            eprintln!("Cannot save update preference: {error:#}");
            self.status = "Update preference changed for this run only".into();
        }
        if self.automatic {
            self.next_check = Instant::now();
        }
    }

    pub(super) fn check_now(&mut self) {
        if !self.can_check() {
            return;
        }
        let Some(platform) = self.platform else {
            return;
        };
        let install = self.install.clone();
        #[cfg(target_os = "linux")]
        let flatpak = self.flatpak;
        let (sender, receiver) = mpsc::channel();
        let started = thread::Builder::new()
            .name("overexile-release-check".into())
            .spawn(move || {
                let result = (|| {
                    #[cfg(target_os = "linux")]
                    if flatpak {
                        let Some(version) =
                            update::check_flatpak_release(env!("CARGO_PKG_VERSION"))?
                        else {
                            return Ok(Outcome::Current);
                        };
                        let _ = sender.send(WorkerEvent::Downloading(version.clone()));
                        flatpak::stage(&version)?;
                        return Ok(Outcome::Prepared(ReadyUpdate::Flatpak(version)));
                    }
                    match update::check_latest(env!("CARGO_PKG_VERSION"), platform)? {
                        ReleaseCheck::UpToDate => Ok(Outcome::Current),
                        ReleaseCheck::Unavailable => Ok(Outcome::Unavailable),
                        ReleaseCheck::Available(candidate) => {
                            if let Some(install) = install {
                                let _ = sender
                                    .send(WorkerEvent::Downloading(candidate.version().to_owned()));
                                Ok(Outcome::Prepared(ReadyUpdate::Portable(
                                    install.stage(&candidate)?,
                                )))
                            } else {
                                Ok(Outcome::Manual(candidate.version().to_owned()))
                            }
                        }
                    }
                })();
                let _ = sender.send(WorkerEvent::Finished(result));
            });
        self.next_check = Instant::now() + CHECK_INTERVAL;
        match started {
            Ok(_) => {
                self.receiver = Some(receiver);
                self.status = if self.flatpak {
                    "Checking for Flatpak updates…"
                } else {
                    "Checking GitHub for updates…"
                }
                .into();
            }
            Err(error) => {
                eprintln!("Cannot start update check: {error}");
                self.status = "Could not start the update check".into();
            }
        }
    }

    pub(super) fn poll(&mut self) {
        // The worker can report the result after native startup is
        // acknowledged. Do not count survival of a process as success,
        // and do not wait until the next user launch to display its result.
        if Instant::now() >= self.next_notice && self.receiver.is_none() && self.prepared.is_none()
        {
            self.next_notice = Instant::now() + Duration::from_secs(1);
            if let Some(notice) = take_notice(&self.dir) {
                self.status = notice_status(notice);
            }
        }
        while let Some(result) = self.receiver.as_ref().map(|rx| rx.try_recv()) {
            match result {
                Ok(WorkerEvent::Downloading(version)) => {
                    self.status = Status::Version(
                        "Downloading and verifying v{version}…",
                        version.trim_start_matches('v').into(),
                    );
                }
                Ok(WorkerEvent::Finished(outcome)) => {
                    self.receiver = None;
                    self.next_check = Instant::now() + CHECK_INTERVAL;
                    match outcome {
                        Ok(Outcome::Current) => self.status = "You have the latest release".into(),
                        Ok(Outcome::Unavailable) => {
                            self.status = "No public release available".into()
                        }
                        Ok(Outcome::Manual(version)) => {
                            self.status = Status::Version(
                                "v{version} available · download from Releases",
                                version.trim_start_matches('v').into(),
                            )
                        }
                        Ok(Outcome::Prepared(prepared)) => {
                            self.status = Status::Version(
                                "v{version} ready · restart to install",
                                prepared.version().trim_start_matches('v').into(),
                            );
                            self.prepared = Some(prepared);
                            self.rotate_toolbar_offer();
                        }
                        Err(error) => {
                            eprintln!("Update check failed: {error:#}");
                            self.status = Status::Detail(
                                "Update unavailable · {detail}",
                                short_error(&error),
                            );
                        }
                    }
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.receiver = None;
                    self.status = "Update worker stopped before completion".into();
                    self.next_check = Instant::now() + CHECK_INTERVAL;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if check_due(
            self.automatic(),
            self.receiver.is_some(),
            self.prepared.is_some(),
            Instant::now(),
            self.next_check,
        ) {
            self.check_now();
        }
    }

    /// A successful launch means the worker is waiting for our install
    /// lock. The caller must now perform its normal orderly shutdown.
    pub(super) fn restart(
        &mut self,
        explicit: bool,
        activity: Activity,
    ) -> Option<super::SessionEnd> {
        self.restart_for_window(explicit, activity, None)
    }

    fn restart_for_window(
        &mut self,
        explicit: bool,
        activity: Activity,
        target: Option<super::GameWindow>,
    ) -> Option<super::SessionEnd> {
        if !restart_allowed(explicit, self.automatic(), activity) {
            return None;
        }
        let update = match self.prepared.take()? {
            ReadyUpdate::Portable(update) => update,
            #[cfg(target_os = "linux")]
            ReadyUpdate::Flatpak(_) => {
                self.offer = None;
                return Some(super::SessionEnd::Reload {
                    target,
                    paused: activity.paused,
                });
            }
        };
        self.offer = None;
        let mut args = relaunch_args(&std::env::args().skip(1).collect::<Vec<_>>());
        if activity.paused {
            args.push("--start-paused".into());
        }
        match update.launch_for_game_window(&args, &self.dir, target) {
            Ok(()) => Some(super::SessionEnd::Quit),
            Err(error) => {
                self.status =
                    Status::Detail("Could not prepare restart · {detail}", short_error(&error));
                eprintln!("Update restart failed: {error:#}");
                self.next_check = Instant::now() + CHECK_INTERVAL;
                None
            }
        }
    }

    pub(super) fn authorize_toolbar_update(&mut self, token: &str, activity: Activity) -> bool {
        if !self
            .offer
            .as_ref()
            .is_some_and(|offer| offer.token == token)
        {
            return false;
        }
        if !toolbar_request_allowed(self.offer.as_ref(), token, activity) {
            // A denied real request cannot be replayed after the game,
            // sign-in or focus context changes. The next layout gets a
            // fresh capability for the same staged release.
            self.rotate_toolbar_offer();
            return false;
        }
        true
    }

    /// The browser accepted leaving the planner. The offer must still match
    /// the one originally requested, even if the page has already disappeared.
    pub(super) fn install_on_reload(
        &mut self,
        token: &str,
        activity: Activity,
        target: Option<super::GameWindow>,
    ) -> Option<super::SessionEnd> {
        self.offer.as_ref().filter(|offer| offer.token == token)?;
        self.restart_for_window(true, activity, target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_capability_cannot_install_from_hidden_or_unrelated_page() {
        let offer = UpdateOffer {
            version: "0.2.0".into(),
            token: "a".repeat(64),
        };
        let active = Activity {
            overlay_visible: true,
            game_screen_open: true,
            ..Activity::default()
        };
        assert!(toolbar_request_allowed(Some(&offer), &offer.token, active));
        assert!(!toolbar_request_allowed(
            Some(&offer),
            &"b".repeat(64),
            active
        ));
        assert!(!toolbar_request_allowed(None, &offer.token, active));
        assert!(!toolbar_request_allowed(
            Some(&offer),
            &offer.token,
            Activity::default()
        ));
        assert!(!toolbar_request_allowed(
            Some(&offer),
            &offer.token,
            Activity {
                authenticating: true,
                ..active
            }
        ));
        assert!(!toolbar_request_allowed(
            Some(&offer),
            &offer.token,
            Activity {
                native_dialog: true,
                ..active
            }
        ));
        assert!(!toolbar_request_allowed(
            Some(&offer),
            &offer.token,
            Activity {
                locked: true,
                ..active
            }
        ));
    }

    #[test]
    fn automatic_restart_waits_for_idle_overlay_and_no_dialogs() {
        let idle = Activity::default();
        assert!(restart_allowed(false, true, idle));
        assert!(!restart_allowed(false, false, idle));
        for active in [
            Activity {
                game_screen_open: true,
                ..idle
            },
            Activity {
                overlay_visible: true,
                ..idle
            },
            Activity {
                planner_only: true,
                ..idle
            },
            Activity {
                authenticating: true,
                ..idle
            },
            Activity {
                native_dialog: true,
                ..idle
            },
            Activity {
                locked: true,
                ..idle
            },
            Activity {
                unsaved_build: true,
                ..idle
            },
        ] {
            assert!(!restart_allowed(false, true, active));
        }
    }

    #[test]
    fn explicit_restart_can_override_idle_policy_but_not_dialogs_or_lock() {
        let active = Activity {
            game_screen_open: true,
            overlay_visible: true,
            planner_only: true,
            ..Activity::default()
        };
        assert!(restart_allowed(true, false, active));
        assert!(!restart_allowed(
            true,
            true,
            Activity {
                authenticating: true,
                ..active
            }
        ));
        assert!(!restart_allowed(
            true,
            true,
            Activity {
                native_dialog: true,
                ..active
            }
        ));
        assert!(!restart_allowed(
            true,
            true,
            Activity {
                locked: true,
                ..active
            }
        ));
    }

    #[test]
    fn relaunch_keeps_profile_backend_and_run_preferences_without_reimporting() {
        let args = [
            "--data-dir",
            "--reimport",
            "--backend",
            "qt",
            "--import-builds",
            "C:/example/builds.json",
            "--reimport",
            "--planner-realm",
            "ptr",
            "--tree-data",
            "/tmp/tree.json",
            "--no-auto-update",
            "--planner-only",
            "--focus-only",
            "--safe",
        ]
        .map(str::to_owned);
        assert_eq!(
            relaunch_args(&args),
            [
                "--data-dir",
                "--reimport",
                "--backend",
                "qt",
                "--tree-data",
                "/tmp/tree.json",
                "--no-auto-update",
                "--planner-only",
                "--focus-only",
                "--safe"
            ]
            .map(str::to_owned)
        );
    }

    #[test]
    fn relaunch_does_not_replay_an_obsolete_start_paused_option() {
        let args = [
            "--start-paused",
            "--planner-only",
            "--data-dir",
            "--start-paused",
        ]
        .map(str::to_owned);
        // Once the user resumes, relaunch must not reset them to paused.
        // Preserve a value which just happens to look like this option.
        assert_eq!(
            relaunch_args(&args),
            ["--planner-only", "--data-dir", "--start-paused"].map(str::to_owned)
        );
    }

    #[test]
    fn automatic_preference_is_persistent_and_malformed_settings_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_preference(dir.path()));
        write_preference(dir.path(), false).unwrap();
        assert!(!read_preference(dir.path()));
        write_preference(dir.path(), true).unwrap();
        assert!(read_preference(dir.path()));
        std::fs::write(dir.path().join(PREFERENCE_FILE), b"not json").unwrap();
        assert!(!read_preference(dir.path()));
    }

    #[test]
    fn automatic_checks_do_not_duplicate_a_download_or_ready_update() {
        let now = std::time::Instant::now();
        assert!(check_due(true, false, false, now, now));
        assert!(!check_due(false, false, false, now, now));
        assert!(!check_due(true, true, false, now, now));
        assert!(!check_due(true, false, true, now, now));
        assert!(!check_due(
            true,
            false,
            false,
            now,
            now + std::time::Duration::from_secs(1)
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn flatpak_toolbar_restart_uses_the_verified_deployment_and_current_pause_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = UpdateManager::new(dir.path(), true).unwrap();
        manager.prepared = Some(ReadyUpdate::Flatpak("0.5.9".into()));
        manager.rotate_toolbar_offer();
        let activity = Activity {
            overlay_visible: true,
            paused: true,
            ..Activity::default()
        };
        let token = manager.toolbar_offer(activity).unwrap().token;
        assert!(manager
            .install_on_reload("wrong-token", activity, None)
            .is_none());
        assert!(manager.restart(false, activity).is_none());
        assert!(manager.authorize_toolbar_update(&token, activity));
        assert!(matches!(
            manager.install_on_reload(&token, activity, None),
            Some(super::super::SessionEnd::Reload {
                target: None,
                paused: true
            })
        ));
        assert!(manager.toolbar_offer(activity).is_none());
    }

    #[test]
    fn staged_versions_and_update_results_follow_language_changes() {
        let fr = Locale::parse("fr").unwrap();
        let downloading = Status::Version("Downloading and verifying v{version}…", "0.5.7".into());
        let success = notice_status(UpdateNotice {
            success: true,
            message: "Installed OverExile 0.5.7.".into(),
        });
        for status in [downloading, success] {
            let translated = status.text(fr);
            assert_ne!(translated, status.text(Locale::default()));
            assert!(translated.contains("0.5.7") && !translated.contains("{version}"));
        }
        let detail = "read /tmp/OverExile: EIO";
        let failure = notice_status(UpdateNotice {
            success: false,
            message: detail.into(),
        });
        assert_ne!(failure.text(fr), failure.text(Locale::default()));
        assert!(failure.text(fr).contains(detail));
    }

    #[test]
    fn update_notice_arriving_after_controller_start_is_consumed() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = UpdateManager::new(dir.path(), true).unwrap();
        fs::write(
            dir.path().join(NOTICE_FILE),
            br#"{"success":true,"message":"Installed OverExile 0.2.0."}"#,
        )
        .unwrap();
        manager.poll();
        assert_eq!(
            manager.status(Locale::default()),
            "Updated · Installed OverExile 0.2.0."
        );
        assert!(!dir.path().join(NOTICE_FILE).exists());
    }
}
