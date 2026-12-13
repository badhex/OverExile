//! The detached update worker. All paths that can be renamed are derived
//! from its own private sibling workspace and a single checked install name.
use super::{
    managed::{bundle_digest, validate_bundle, ARCHIVE_FILE},
    paths,
    release::{ArchiveIdentity, Version},
    startup::{AckKind, StartupAck},
    ManagedInstall, Platform, PreparedUpdate,
};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TICKET_FILE: &str = "ticket.json";
const MAX_TICKET: u64 = 64 * 1024;
const RESULT_FILE: &str = "update-result.json";
const WAIT_FOR_APP: Duration = Duration::from_secs(120);
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    schema: u32,
    install_name: String,
    old_version: String,
    new_version: String,
    platform: Platform,
    archive: ArchiveIdentity,
    staged_digest: String,
    args: Vec<String>,
    cwd: PathBuf,
    data_dir: PathBuf,
}

struct Work {
    workspace: PathBuf,
    _workspace_guard: paths::WorkspaceGuard,
    install: ManagedInstall,
    ticket: Ticket,
}

pub(super) fn launch(
    prepared: PreparedUpdate,
    args: &[String],
    data_dir: &Path,
    target: Option<crate::game::GameWindow>,
) -> Result<()> {
    let PreparedUpdate {
        install,
        version,
        workspace,
        identity,
        staged_digest,
    } = prepared;
    let platform = install.platform;
    validate_bundle(&install.root, platform, &install.version)?;
    let root = workspace.path();
    paths::check_workspace(root)?;
    ensure!(
        root.parent() == install.root.parent(),
        "update workspace is not beside the installation"
    );
    validate_bundle(&root.join(platform.staged_name()), platform, &version)?;

    let data_dir = fs::canonicalize(data_dir).context("cannot locate update result directory")?;
    let cwd = std::env::current_dir()
        .and_then(fs::canonicalize)
        .unwrap_or_else(|_| install.root.clone());
    let ticket = Ticket {
        schema: 1,
        install_name: install
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .context("invalid install name")?
            .to_owned(),
        old_version: install.version.clone(),
        new_version: version,
        platform,
        archive: identity,
        staged_digest,
        args: args.to_vec(),
        cwd,
        data_dir,
    };
    validate_ticket(&ticket, root, &install.root)?;
    let bytes = serde_json::to_vec(&ticket)?;
    ensure!(
        bytes.len() as u64 <= MAX_TICKET,
        "update ticket exceeds size limit"
    );

    // Copy only our already-installed updater. It must run outside both
    // bundled trees, particularly on Windows, where loaded executables
    // cannot be replaced.
    let worker_path = root.join(platform.worker_name());
    let source = paths::checked_file(&install.root, platform.updater_rel())?
        .context("packaged updater missing")?;
    let mut worker = paths::new_file(&worker_path)?;
    let size = io::copy(
        &mut File::open(source)?.take(paths::MAX_FILE + 1),
        &mut worker,
    )?;
    ensure!(
        (1..=paths::MAX_FILE).contains(&size),
        "invalid packaged updater size"
    );
    worker.sync_all()?;
    drop(worker);
    paths::set_file_mode(&worker_path, true)?;

    let ticket_path = root.join(TICKET_FILE);
    let mut ticket_file = paths::new_file(&ticket_path)?;
    ticket_file.write_all(&bytes)?;
    ticket_file.sync_all()?;
    drop(ticket_file);
    let log = paths::new_file(&root.join("worker.log"))?;
    let mut command = Command::new(&worker_path);
    if let Some(target) = target {
        command.env(crate::game::RELOAD_TARGET, serde_json::to_string(&target)?);
    }
    hide_console(&mut command);
    command
        .arg("--ticket")
        .arg(ticket_path)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    retry_spawn(Duration::from_secs(2), || command.spawn())
        .context("start detached OverExile updater")?;
    // Keep the ticket, diagnostic log and previous bundle for recovery.
    // On an earlier error TempDir instead cleans up the unused workspace.
    workspace.keep();
    Ok(())
}

pub fn run_worker(ticket: &Path) -> Result<()> {
    let work = Work::read(ticket, &std::env::current_exe()?)?;
    work.execute()
}

fn validate_ticket(ticket: &Ticket, workspace: &Path, installed: &Path) -> Result<()> {
    ensure!(ticket.schema == 1, "unsupported update ticket schema");
    ensure!(
        Platform::current() == Some(ticket.platform),
        "update ticket platform mismatch"
    );
    ensure!(
        ticket.old_version == env!("CARGO_PKG_VERSION"),
        "ticket does not match this updater version"
    );
    let old = Version::parse(&ticket.old_version).context("invalid old release version")?;
    let new = Version::parse(&ticket.new_version).context("invalid new release version")?;
    ensure!(new > old, "update ticket is not for a newer release");
    ensure!(
        paths::install_name(&ticket.install_name),
        "invalid ticket install name"
    );
    ensure!(
        ticket.archive.sha256.len() == 64
            && ticket.archive.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && ticket.staged_digest.len() == 64
            && ticket.staged_digest.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=super::release::MAX_ARCHIVE).contains(&ticket.archive.size),
        "invalid ticket content identity"
    );
    ensure!(ticket.args.len() <= 128, "too many relaunch arguments");
    ensure!(
        ticket.args.iter().all(|arg| !arg.contains('\0'))
            && ticket.args.iter().map(String::len).sum::<usize>() <= 16 * 1024,
        "invalid relaunch arguments"
    );
    ensure!(
        ticket.cwd.is_absolute() && ticket.data_dir.is_absolute(),
        "invalid ticket directory"
    );
    // Never write update diagnostics inside a replaced bundle, or use the
    // updater workspace as a browser/profile directory.
    ensure!(
        !ticket.data_dir.starts_with(installed) && !ticket.data_dir.starts_with(workspace),
        "profile data must be outside the update bundle"
    );
    Ok(())
}

impl Work {
    fn read(ticket_path: &Path, executable: &Path) -> Result<Self> {
        ensure!(
            ticket_path.is_absolute()
                && ticket_path.file_name().and_then(|name| name.to_str()) == Some(TICKET_FILE),
            "invalid update ticket location"
        );
        let workspace = ticket_path.parent().context("invalid update workspace")?;
        let workspace_guard = paths::check_workspace(workspace)?;
        let workspace = fs::canonicalize(workspace)?;
        let platform = Platform::current().context("unsupported update platform")?;
        let worker = workspace.join(platform.worker_name());
        paths::plain_file(&worker)?;
        ensure!(
            fs::canonicalize(executable)? == worker,
            "worker must run from its own update workspace"
        );
        let ticket: Ticket = serde_json::from_slice(&paths::read_small_file(
            &workspace.join(TICKET_FILE),
            MAX_TICKET,
        )?)
        .context("invalid update ticket")?;
        ensure!(
            paths::install_name(&ticket.install_name),
            "invalid ticket install name"
        );
        let root = workspace
            .parent()
            .context("invalid update parent")?
            .join(&ticket.install_name);
        ensure!(
            !platform.is_mac() || root.extension().and_then(|name| name.to_str()) == Some("app"),
            "expected a macOS app bundle"
        );
        validate_ticket(&ticket, &workspace, &root)?;
        Ok(Self {
            install: ManagedInstall {
                root,
                version: ticket.old_version.clone(),
                platform,
            },
            workspace,
            _workspace_guard: workspace_guard,
            ticket,
        })
    }

    fn execute(&self) -> Result<()> {
        self.execute_with_timeout(STARTUP_TIMEOUT)
    }

    fn execute_with_timeout(&self, startup_timeout: Duration) -> Result<()> {
        // Serialize competing workers independently of the shared app lock.
        // Keep this lock past relaunch; otherwise a second worker could take
        // the app's lock just as the replacement controller is starting.
        let operation = match self.install.open_lock(true).and_then(|file| {
            wait_exclusive(&file, WAIT_FOR_APP)?;
            Ok(file)
        }) {
            Ok(file) => file,
            Err(error) => return self.failure(error.into(), false, startup_timeout),
        };
        let install_lock = match self.install.open_lock(false) {
            Ok(file) => file,
            Err(error) => return self.failure(error.into(), true, startup_timeout),
        };
        if let Err(error) = wait_exclusive(&install_lock, WAIT_FOR_APP) {
            // A second app instance may still be running. Do not interrupt
            // it. Relaunch the still-installed version for this profile.
            drop(install_lock);
            return self.failure(error.into(), true, startup_timeout);
        }

        let platform = self.install.platform;
        let root = &self.install.root;
        let staged = self.workspace.join(platform.staged_name());
        let previous = self.workspace.join(platform.previous_name());
        let failed = self.workspace.join(platform.failed_name());

        let swap = self
            .verify_locked(&staged)
            .and_then(|_| paths::absent(&failed))
            .and_then(|_| swap_bundle(root, &staged, &previous));
        drop(install_lock);
        if let Err(error) = swap {
            return self.failure(error, true, startup_timeout);
        }

        // The replacement must acquire its shared lock and explicitly
        // acknowledge native initialization, not merely survive a timer.
        match self.relaunch(AckKind::Replacement, startup_timeout) {
            StartupOutcome::Ready => {
                self.notice(
                    true,
                    &format!("Installed OverExile {}.", self.ticket.new_version),
                );
            }
            StartupOutcome::Unconfirmed(error) => {
                // The child might still be running. Never kill it or move
                // its bundle underneath it; retain the previous release.
                return self.failure(
                    anyhow::anyhow!("Replacement startup unconfirmed: {error:#}; previous bundle retained at {}", previous.display()),
                    false, startup_timeout,
                );
            }
            StartupOutcome::Failed(launch_error) => {
                // We know the child never started or exited before ack.
                // Reacquire the lock before changing the installed bundle.
                let undo = (|| -> Result<()> {
                    let lock = self.install.open_lock(false)?;
                    wait_exclusive(&lock, WAIT_FOR_APP)?;
                    ensure!(
                        bundle_digest(root, platform, &self.ticket.new_version)?
                            == self.ticket.staged_digest,
                        "installed replacement has changed; refusing automatic rollback"
                    );
                    validate_bundle(&previous, platform, &self.ticket.old_version)?;
                    rollback_bundle(root, &previous, &failed)
                })();
                match undo {
                    Ok(()) => return self.failure(
                        launch_error.context("replacement failed to start; original bundle restored"),
                        true, startup_timeout,
                    ),
                    Err(error) => return self.failure(
                        anyhow::anyhow!("{launch_error:#}; rollback unavailable: {error:#}; previous bundle: {}", previous.display()),
                        false, startup_timeout,
                    ),
                }
            }
        }
        drop(operation);
        // The previous bundle and diagnostic information are intentionally
        // retained. A later update uses a fresh sibling workspace.
        Ok(())
    }

    fn verify_locked(&self, staged: &Path) -> Result<()> {
        let platform = self.install.platform;
        let root = &self.install.root;
        paths::plain_dir(root)?;
        ensure!(
            fs::canonicalize(root)? == *root,
            "installed directory changed"
        );
        validate_bundle(root, platform, &self.ticket.old_version)?;
        paths::check_workspace(&self.workspace)?;
        let archive = self.workspace.join(ARCHIVE_FILE);
        paths::plain_file(&archive)?;
        self.ticket.archive.verify(&archive)?;
        validate_staged(staged, &self.workspace, platform, &self.ticket.new_version)?;
        ensure!(
            bundle_digest(staged, platform, &self.ticket.new_version)? == self.ticket.staged_digest,
            "verified staged release has changed"
        );
        Ok(())
    }

    fn relaunch(&self, kind: AckKind, timeout: Duration) -> StartupOutcome {
        let root = &self.install.root;
        let cwd = if paths::plain_dir(&self.ticket.cwd).is_ok()
            && fs::canonicalize(&self.ticket.cwd).is_ok_and(|cwd| cwd == self.ticket.cwd)
        {
            &self.ticket.cwd
        } else {
            root
        };
        relaunch(
            &root.join(self.install.platform.main_rel()),
            &self.ticket.args,
            cwd,
            &self.workspace,
            kind,
            timeout,
        )
    }

    fn failure(
        &self,
        error: anyhow::Error,
        restart_original: bool,
        timeout: Duration,
    ) -> Result<()> {
        let mut message = format!("{error:#}");
        if restart_original
            && validate_bundle(
                &self.install.root,
                self.install.platform,
                &self.ticket.old_version,
            )
            .is_ok()
        {
            match self.relaunch(AckKind::Recovery, timeout) {
                StartupOutcome::Ready => message.push_str("; original OverExile restarted"),
                StartupOutcome::Failed(error) => {
                    message.push_str(&format!("; original launch failed: {error:#}"))
                }
                StartupOutcome::Unconfirmed(error) => {
                    message.push_str(&format!("; original startup unconfirmed: {error:#}"))
                }
            }
        }
        self.notice(false, &message);
        bail!("{message}")
    }

    fn notice(&self, success: bool, message: &str) {
        if let Err(error) = write_notice(
            &self.ticket.data_dir,
            &self.install.root,
            &self.workspace,
            success,
            message,
        ) {
            eprintln!("Cannot save update result: {error:#}");
        }
    }
}

fn wait_exclusive(file: &File, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        match fs2::FileExt::try_lock_exclusive(file) {
            Ok(()) => return Ok(()),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
            {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "another OverExile instance is still running",
                    ));
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(error),
        }
    }
}

fn rename_to_absent(from: &Path, to: &Path) -> Result<()> {
    // Windows may retain executable or DLL image handles after the
    // controller releases its shared lock during normal shutdown.
    let timeout = if cfg!(windows) {
        Duration::from_secs(10)
    } else {
        Duration::ZERO
    };
    rename_with_retry(from, to, timeout, |from, to| fs::rename(from, to))
}

/// Newly staged executables can briefly have outstanding write/image
/// handles (including a close-on-exec descriptor inherited by another
/// concurrently starting child). Retry only transient OS sharing errors.
fn retry_spawn<T>(timeout: Duration, mut spawn: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let deadline = Instant::now() + timeout;
    loop {
        match spawn() {
            Err(error)
                if Instant::now() < deadline
                    && ((cfg!(unix) && error.raw_os_error() == Some(26))
                        || (cfg!(windows)
                            && matches!(error.raw_os_error(), Some(5 | 32 | 33)))) =>
            {
                // ETXTBSY on supported Unix platforms, or the Windows
                // access/sharing/lock errors used for directory swaps.
                thread::sleep(
                    Duration::from_millis(50)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            result => return result,
        }
    }
}

fn rename_with_retry(
    from: &Path,
    to: &Path,
    timeout: Duration,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        // The destination might appear while we wait. Never replace or
        // remove someone else's directory as part of our retry.
        paths::absent(to)?;
        match rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error)
                if Instant::now() < deadline
                    && matches!(error.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                // Windows ACCESS_DENIED / SHARING_VIOLATION / LOCK_VIOLATION.
                thread::sleep(
                    Duration::from_millis(100)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn swap_bundle(root: &Path, staged: &Path, previous: &Path) -> Result<()> {
    rename_to_absent(root, previous)
        .context("cannot move original install to recovery directory")?;
    if let Err(error) = rename_to_absent(staged, root) {
        if let Err(restore) = rename_to_absent(previous, root) {
            bail!("cannot install replacement: {error:#}; cannot restore original: {restore:#}; recovery bundle: {}", previous.display());
        }
        return Err(error.context("cannot install replacement; original bundle restored"));
    }
    Ok(())
}

fn rollback_bundle(root: &Path, previous: &Path, failed: &Path) -> Result<()> {
    rename_to_absent(root, failed).context("cannot move failed replacement")?;
    if let Err(error) = rename_to_absent(previous, root) {
        if let Err(restore) = rename_to_absent(failed, root) {
            bail!("cannot restore previous bundle: {error:#}; cannot restore replacement: {restore:#}; recovery bundle: {}", previous.display());
        }
        return Err(error.context("cannot restore previous bundle; replacement retained"));
    }
    Ok(())
}

#[derive(Debug)]
enum StartupOutcome {
    Ready,
    Failed(anyhow::Error),
    Unconfirmed(anyhow::Error),
}

fn relaunch(
    exe: &Path,
    args: &[String],
    cwd: &Path,
    workspace: &Path,
    kind: AckKind,
    timeout: Duration,
) -> StartupOutcome {
    let ack = match StartupAck::pending(workspace, kind) {
        Ok(ack) => ack,
        Err(error) => return StartupOutcome::Failed(error),
    };
    let mut command = Command::new(exe);
    command
        .args(args)
        .current_dir(cwd)
        .env("OVEREXILE_SKIP_AUTO_UPDATE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    ack.configure(&mut command);
    // Recovery can relaunch an older Windows build with a console subsystem.
    hide_console(&mut command);
    let mut child = match retry_spawn(Duration::from_secs(2), || command.spawn()) {
        Ok(child) => child,
        Err(error) => {
            return StartupOutcome::Failed(anyhow::Error::from(error).context("relaunch OverExile"))
        }
    };
    let deadline = Instant::now() + timeout;
    let mut last_ack_error = None;
    loop {
        let received = ack.received();
        if matches!(received, Ok(true)) {
            return StartupOutcome::Ready;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // It may have written the ack between the previous read
                // and exit. If not, even exit zero is a startup failure.
                if matches!(ack.received(), Ok(true)) {
                    return StartupOutcome::Ready;
                }
                return StartupOutcome::Failed(anyhow::anyhow!(
                    "OverExile exited before startup acknowledgment ({status})"
                ));
            }
            Ok(None) => {}
            Err(error) => return StartupOutcome::Unconfirmed(error.into()),
        }
        if let Err(error) = received {
            // Antivirus or a sharing violation may momentarily prevent
            // reading the newly created file. Keep waiting while bounded.
            last_ack_error = Some(error);
        }
        if Instant::now() >= deadline {
            let message =
                "controller did not acknowledge startup before timeout; process was still running";
            return StartupOutcome::Unconfirmed(match last_ack_error {
                Some(error) => error.context(message),
                None => anyhow::anyhow!("{message}"),
            });
        }
        thread::sleep(
            Duration::from_millis(50).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}

pub(super) fn validate_staged(
    root: &Path,
    _workspace: &Path,
    platform: Platform,
    version: &str,
) -> Result<()> {
    validate_bundle(root, platform, version)?;
    #[cfg(target_os = "macos")]
    if platform.is_mac() {
        let mut child = Command::new("/usr/bin/codesign")
            .env_clear()
            .args(["--verify", "--deep", "--strict"])
            .arg(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("verify macOS release signature")?;
        ensure!(
            wait_probe(&mut child, Instant::now() + PROBE_TIMEOUT)?.success(),
            "invalid macOS application signature"
        );
    }
    Ok(())
}

pub(super) fn probe_versions(
    root: &Path,
    workspace: &Path,
    platform: Platform,
    version: &str,
) -> Result<()> {
    ensure!(
        Platform::current() == Some(platform),
        "cannot preflight a foreign executable"
    );
    let home = workspace.join("probe-home");
    fs::create_dir(&home)?;
    probe(
        &root.join(platform.main_rel()),
        root,
        &home,
        &format!("OverExile {version}\n"),
    )?;
    probe(
        &root.join(platform.updater_rel()),
        root,
        &home,
        &format!("OverExile updater {version}\n"),
    )?;
    Ok(())
}

fn probe(exe: &Path, cwd: &Path, home: &Path, expected: &str) -> Result<()> {
    // Never start a new release against the current user's profile or the
    // active display just to check its version. This happens only *after*
    // verification of the release archive, inventory and macOS signature.
    let mut command = Command::new(exe);
    command
        .arg("--version")
        .current_dir(cwd)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_DATA_HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_CACHE_HOME", home)
        .env("APPDATA", home)
        .env("LOCALAPPDATA", home)
        .env("TMPDIR", home)
        .env("TMP", home)
        .env("TEMP", home)
        .env("OVEREXILE_SKIP_AUTO_UPDATE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    hide_console(&mut command);
    let mut child = retry_spawn(Duration::from_secs(2), || command.spawn())
        .context("start release version preflight")?;
    let stdout = child
        .stdout
        .take()
        .context("missing version preflight output")?;
    let (send, receive) = mpsc::sync_channel(1);
    // Drain at most this small response while the child runs. A misbehaving
    // executable cannot fill a log or make us wait forever on its pipe.
    thread::spawn(move || {
        let mut output = Vec::new();
        let result = stdout.take(257).read_to_end(&mut output).map(|_| output);
        let _ = send.send(result);
    });
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let status = wait_probe(&mut child, deadline)?;
    ensure!(
        status.success(),
        "release version preflight failed ({status})"
    );
    let output = receive
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .context("release version preflight did not close its output pipe")??;
    ensure!(
        output.len() <= 256,
        "release version preflight output too large"
    );
    let output = std::str::from_utf8(&output)?;
    ensure!(
        output == expected || output.replace("\r\n", "\n") == expected,
        "release executable version does not match its marker"
    );
    Ok(())
}

fn wait_probe(child: &mut Child, deadline: Instant) -> Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            // This is only the version/signature probe child created above,
            // never a user's running instance or game.
            let _ = child.kill();
            let _ = child.wait();
            bail!("release preflight timed out");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn hide_console(_command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
}

#[derive(Serialize)]
struct Notice<'a> {
    success: bool,
    message: &'a str,
}

fn write_notice(
    dir: &Path,
    root: &Path,
    workspace: &Path,
    success: bool,
    message: &str,
) -> Result<()> {
    paths::plain_dir(dir)?;
    let canonical = fs::canonicalize(dir)?;
    ensure!(
        canonical == dir && !canonical.starts_with(root) && !canonical.starts_with(workspace),
        "update result directory changed"
    );
    let path = dir.join(RESULT_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => ensure!(
            paths::is_plain_file(&metadata),
            "invalid existing update result"
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let short: String = message.chars().take(512).collect();
    let bytes = serde_json::to_vec(&Notice {
        success,
        message: &short,
    })?;
    ensure!(bytes.len() <= 4096, "update result is too large");
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn swaps_entire_bundle_and_keeps_previous_for_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("installed");
        let staged = temp.path().join("staged");
        let previous = temp.path().join("previous");
        let failed = temp.path().join("failed");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&staged).unwrap();
        fs::write(root.join("old-helper"), b"old bundle").unwrap();
        fs::write(staged.join("new-helper"), b"new bundle").unwrap();
        swap_bundle(&root, &staged, &previous).unwrap();
        assert!(!staged.exists());
        assert!(!root.join("old-helper").exists());
        assert_eq!(fs::read(root.join("new-helper")).unwrap(), b"new bundle");
        assert_eq!(
            fs::read(previous.join("old-helper")).unwrap(),
            b"old bundle"
        );
        rollback_bundle(&root, &previous, &failed).unwrap();
        assert_eq!(fs::read(root.join("old-helper")).unwrap(), b"old bundle");
        assert!(!root.join("new-helper").exists());
        assert_eq!(fs::read(failed.join("new-helper")).unwrap(), b"new bundle");
    }

    #[test]
    fn unsuccessful_second_rename_restores_original() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("installed");
        let staged = temp.path().join("missing");
        let previous = temp.path().join("previous");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("app"), b"original").unwrap();
        assert!(swap_bundle(&root, &staged, &previous).is_err());
        assert_eq!(fs::read(root.join("app")).unwrap(), b"original");
        assert!(!previous.exists());
    }

    #[test]
    fn never_overwrites_existing_recovery_directory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("installed");
        let staged = temp.path().join("staged");
        let previous = temp.path().join("previous");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&staged).unwrap();
        fs::create_dir(&previous).unwrap();
        fs::write(root.join("app"), b"original").unwrap();
        assert!(swap_bundle(&root, &staged, &previous).is_err());
        assert_eq!(fs::read(root.join("app")).unwrap(), b"original");
        assert!(previous.is_dir() && staged.is_dir());
    }

    #[test]
    fn rename_retries_transient_windows_sharing_violation() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("old");
        let destination = temp.path().join("backup");
        fs::create_dir(&original).unwrap();
        fs::write(original.join("file"), b"old").unwrap();
        let mut first = true;
        rename_with_retry(
            &original,
            &destination,
            Duration::from_secs(1),
            |from, to| {
                if first {
                    first = false;
                    return Err(io::Error::from_raw_os_error(32)); // Windows sharing violation.
                }
                fs::rename(from, to)
            },
        )
        .unwrap();
        assert!(!original.exists());
        assert_eq!(fs::read(destination.join("file")).unwrap(), b"old");
    }

    #[test]
    fn rename_rechecks_destination_before_retrying() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("old");
        let destination = temp.path().join("backup");
        fs::create_dir(&original).unwrap();
        fs::write(original.join("file"), b"old").unwrap();
        let mut first = true;
        assert!(rename_with_retry(
            &original,
            &destination,
            Duration::from_secs(1),
            |from, to| {
                if first {
                    first = false;
                    fs::create_dir(to)?;
                    return Err(io::Error::from_raw_os_error(32));
                }
                fs::rename(from, to)
            }
        )
        .is_err());
        assert_eq!(fs::read(original.join("file")).unwrap(), b"old");
        assert!(destination.is_dir());
        assert!(fs::read_dir(destination).unwrap().next().is_none());
    }

    #[cfg(unix)]
    fn script(path: &Path, content: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, content.as_bytes()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn process_start_retries_transient_executable_file_busy() {
        let mut calls = 0;
        let result = retry_spawn(Duration::from_millis(250), || {
            calls += 1;
            if calls == 1 {
                Err(io::Error::from_raw_os_error(26)) // ETXTBSY
            } else {
                Ok("started")
            }
        });
        assert_eq!(result.unwrap(), "started");
        assert_eq!(calls, 2);
    }

    #[cfg(unix)]
    #[test]
    fn relaunches_same_args_and_cwd_with_one_startup_check_skipped() {
        let temp = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temp.path()).unwrap();
        let workspace = paths::private_workspace(&parent).unwrap();
        let work = parent.join("old-working-directory");
        fs::create_dir(&work).unwrap();
        let outcome = relaunch(
            Path::new("/bin/sh"),
            &[
                "-c".into(),
                "printf '%s\\n' \"$OVEREXILE_SKIP_AUTO_UPDATE\" \"$@\" > result\nprintf '%s' \"$OVEREXILE_UPDATE_ACK_TOKEN\" > \"$OVEREXILE_UPDATE_ACK_PATH\"\n".into(),
                "OverExile".into(),
                "--data-dir".into(),
                "relative-profile".into(),
            ],
            &work,
            workspace.path(),
            AckKind::Replacement,
            Duration::from_secs(5),
        );
        assert!(matches!(outcome, StartupOutcome::Ready), "{outcome:?}");
        assert_eq!(
            fs::read_to_string(work.join("result")).unwrap(),
            "1\n--data-dir\nrelative-profile\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn exit_before_startup_ack_even_zero_is_failure() {
        let temp = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temp.path()).unwrap();
        for code in [0, 3] {
            let workspace = paths::private_workspace(&parent).unwrap();
            assert!(matches!(
                relaunch(
                    Path::new("/bin/sh"),
                    &["-c".into(), format!("exit {code}")],
                    &parent,
                    workspace.path(),
                    AckKind::Replacement,
                    Duration::from_secs(2)
                ),
                StartupOutcome::Failed(_)
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn running_child_without_ack_times_out_without_being_stopped() {
        let temp = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temp.path()).unwrap();
        let workspace = paths::private_workspace(&parent).unwrap();
        // A fixed, short child sleep is racy on a loaded test host. Keep
        // the child alive until the timeout is observed, with an independent
        // bounded exit even if the test itself fails.
        let outcome = relaunch(
            Path::new("/bin/sh"),
            &[
                "-c".into(),
                "n=0; while [ ! -f release-child ] && [ \"$n\" -lt 500 ]; do sleep 0.01; n=$((n+1)); done; [ -f release-child ] && printf finished > witness".into(),
            ],
            &parent,
            workspace.path(),
            AckKind::Replacement,
            Duration::from_millis(20),
        );
        fs::write(parent.join("release-child"), b"continue").unwrap();
        assert!(
            matches!(outcome, StartupOutcome::Unconfirmed(_)),
            "{outcome:?}"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while !parent.join("witness").exists() {
            assert!(Instant::now() < deadline, "unconfirmed child was stopped");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn preflight_requires_exact_version_without_using_real_home() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("overexile");
        let home = temp.path().join("temporary-home");
        fs::create_dir(&home).unwrap();
        script(&exe, "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\n[ -d \"$HOME\" ] || exit 2\nprintf 'OverExile 2.0.0\\n'\n");
        probe(&exe, temp.path(), &home, "OverExile 2.0.0\n").unwrap();
        assert!(probe(&exe, temp.path(), &home, "OverExile 2.0.1\n").is_err());
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn worker_fixture(valid_replacement: bool) -> (tempfile::TempDir, Work, PathBuf, PathBuf) {
        use crate::update::{managed::tests::fixture, release::hex};
        use sha2::{Digest, Sha256};
        let temp = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temp.path()).unwrap();
        let root = parent.join("install");
        let profile = parent.join("fixture-profile");
        fs::create_dir(&profile).unwrap();
        let old = env!("CARGO_PKG_VERSION");
        let new = "999.0.0";
        let main = fixture(&root, Platform::LinuxX86_64, old);
        fs::copy("/bin/sh", main).unwrap();
        let workspace = paths::private_workspace(&parent).unwrap();
        let staged = workspace.path().join("staged");
        let main = fixture(&staged, Platform::LinuxX86_64, new);
        if valid_replacement {
            fs::copy("/bin/sh", main).unwrap();
        }
        // The worker receives an already verified stage, and checks both the
        // archive identity and exact staged bytes again under the run lock.
        let archive = workspace.path().join(ARCHIVE_FILE);
        let gzip = flate2::write::GzEncoder::new(
            File::create(&archive).unwrap(),
            flate2::Compression::fast(),
        );
        let mut tar = tar::Builder::new(gzip);
        tar.append_dir_all("overexile-v999.0.0-linux-x86_64", &staged)
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let archive_data = fs::read(&archive).unwrap();
        let identity = ArchiveIdentity {
            size: archive_data.len() as u64,
            sha256: hex(&Sha256::digest(&archive_data)),
        };
        let worker = workspace.path().join("overexile-updater");
        fs::copy(root.join("overexile-updater"), &worker).unwrap();
        let startup_script = parent.join("fixture-controller.sh");
        fs::write(
            &startup_script,
            "printf '%s' \"$OVEREXILE_UPDATE_ACK_TOKEN\" > \"$OVEREXILE_UPDATE_ACK_PATH\"\n",
        )
        .unwrap();
        let ticket = Ticket {
            schema: 1,
            install_name: "install".into(),
            old_version: old.into(),
            new_version: new.into(),
            platform: Platform::LinuxX86_64,
            archive: identity,
            staged_digest: bundle_digest(&staged, Platform::LinuxX86_64, new).unwrap(),
            args: vec![startup_script.to_str().unwrap().to_owned()],
            cwd: parent,
            data_dir: profile,
        };
        let ticket_path = workspace.path().join(TICKET_FILE);
        fs::write(&ticket_path, serde_json::to_vec(&ticket).unwrap()).unwrap();
        let work = Work::read(&ticket_path, &worker).unwrap();
        workspace.keep();
        (temp, work, ticket_path, worker)
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn worker_replaces_only_the_verified_bundle_and_relaunches() {
        let (_temp, work, _ticket, _worker) = worker_fixture(true);
        work.execute().unwrap();
        validate_bundle(&work.install.root, Platform::LinuxX86_64, "999.0.0").unwrap();
        validate_bundle(
            &work.workspace.join("previous"),
            Platform::LinuxX86_64,
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        let result: serde_json::Value =
            serde_json::from_slice(&fs::read(work.ticket.data_dir.join(RESULT_FILE)).unwrap())
                .unwrap();
        assert_eq!(result["success"], true);
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn worker_rolls_back_replacement_that_cannot_start() {
        let (_temp, work, _ticket, _worker) = worker_fixture(false);
        assert!(work.execute().is_err());
        validate_bundle(
            &work.install.root,
            Platform::LinuxX86_64,
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        validate_bundle(
            &work.workspace.join("failed"),
            Platform::LinuxX86_64,
            "999.0.0",
        )
        .unwrap();
        assert!(!work.workspace.join("previous").exists());
        let result: serde_json::Value =
            serde_json::from_slice(&fs::read(work.ticket.data_dir.join(RESULT_FILE)).unwrap())
                .unwrap();
        assert_eq!(result["success"], false);
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn worker_rolls_back_clean_exit_before_ack_and_confirms_original_restart() {
        let (_temp, work, _, _) = worker_fixture(true);
        // This fixture deliberately returns exit zero before acknowledging
        // the replacement, but acknowledges the recovery controller.
        fs::write(&work.ticket.args[0],
            "case \"$OVEREXILE_UPDATE_ACK_PATH\" in */startup-ready) exit 0 ;; esac\nprintf '%s' \"$OVEREXILE_UPDATE_ACK_TOKEN\" > \"$OVEREXILE_UPDATE_ACK_PATH\"\n").unwrap();
        assert!(work.execute_with_timeout(Duration::from_secs(2)).is_err());
        validate_bundle(
            &work.install.root,
            Platform::LinuxX86_64,
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        validate_bundle(
            &work.workspace.join("failed"),
            Platform::LinuxX86_64,
            "999.0.0",
        )
        .unwrap();
        let result: serde_json::Value =
            serde_json::from_slice(&fs::read(work.ticket.data_dir.join(RESULT_FILE)).unwrap())
                .unwrap();
        assert_eq!(result["success"], false);
        assert!(result["message"]
            .as_str()
            .unwrap()
            .contains("original OverExile restarted"));
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn worker_timeout_retains_new_install_and_backup_without_killing_child() {
        let (_temp, work, _, _) = worker_fixture(true);
        fs::write(
            &work.ticket.args[0],
            "n=0; while [ ! -f release-child ] && [ \"$n\" -lt 500 ]; do sleep 0.01; n=$((n+1)); done; [ -f release-child ] && printf finished > fixture-witness\n",
        )
        .unwrap();
        let result = work.execute_with_timeout(Duration::from_millis(20));
        fs::write(work.ticket.cwd.join("release-child"), b"continue").unwrap();
        assert!(result.is_err());
        validate_bundle(&work.install.root, Platform::LinuxX86_64, "999.0.0").unwrap();
        validate_bundle(
            &work.workspace.join("previous"),
            Platform::LinuxX86_64,
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        assert!(!work.workspace.join("failed").exists());
        let result: serde_json::Value =
            serde_json::from_slice(&fs::read(work.ticket.data_dir.join(RESULT_FILE)).unwrap())
                .unwrap();
        assert_eq!(result["success"], false);
        assert!(result["message"].as_str().unwrap().contains("unconfirmed"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !work.ticket.cwd.join("fixture-witness").exists() {
            assert!(
                Instant::now() < deadline,
                "unconfirmed replacement was stopped"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn worker_refuses_tampered_stage_and_arbitrary_install_paths() {
        let (_temp, work, ticket_path, worker) = worker_fixture(true);
        fs::write(
            work.workspace.join("staged/README.md"),
            b"modified after verification",
        )
        .unwrap();
        assert!(work.execute().is_err());
        validate_bundle(
            &work.install.root,
            Platform::LinuxX86_64,
            env!("CARGO_PKG_VERSION"),
        )
        .unwrap();
        assert!(!work.workspace.join("previous").exists());
        let mut ticket = work.ticket;
        ticket.install_name = "../install".into();
        fs::write(&ticket_path, serde_json::to_vec(&ticket).unwrap()).unwrap();
        assert!(Work::read(&ticket_path, &worker).is_err());
        assert!(Work::read(&ticket_path, std::env::current_exe().unwrap().as_path()).is_err());
    }
}
