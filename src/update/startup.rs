//! One-shot acknowledgment from a relaunched native controller.
use super::{paths, release::hex, Platform};
use anyhow::{ensure, Context, Result};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

const ACK_PATH: &str = "OVEREXILE_UPDATE_ACK_PATH";
const ACK_TOKEN: &str = "OVEREXILE_UPDATE_ACK_TOKEN";
const READY_FILE: &str = "startup-ready";
const RECOVERY_FILE: &str = "recovery-ready";

#[derive(Clone, Copy)]
pub(super) enum AckKind {
    Replacement,
    Recovery,
}

/// A private, one-use startup acknowledgment. The app consumes these
/// environment variables before it launches any native helper or WebView.
pub struct StartupAck {
    path: PathBuf,
    token: String,
}

impl StartupAck {
    pub fn from_env() -> Option<Self> {
        let path = env::var_os(ACK_PATH);
        let token = env::var_os(ACK_TOKEN);
        // Neither a browser nor its child processes should receive the
        // acknowledgment capability, even if the provided values are invalid.
        env::remove_var(ACK_PATH);
        env::remove_var(ACK_TOKEN);
        if path.is_none() && token.is_none() {
            return None;
        }
        let result = (|| -> Result<Self> {
            let path = PathBuf::from(path.context("missing startup acknowledgment path")?);
            let token = token
                .context("missing startup acknowledgment token")?
                .into_string()
                .ok()
                .context("invalid startup acknowledgment token")?;
            Self::for_controller(path, token, &env::current_exe()?)
        })();
        match result {
            Ok(ack) => Some(ack),
            Err(error) => {
                eprintln!("Ignoring invalid update startup acknowledgment: {error:#}");
                None
            }
        }
    }

    fn for_controller(path: PathBuf, token: String, exe: &Path) -> Result<Self> {
        let ack = Self { path, token };
        let (workspace, _guard) = ack.validate()?;
        let platform = Platform::current().context("unsupported update platform")?;
        let exe = fs::canonicalize(exe)?;
        let relative = Path::new(platform.main_rel());
        ensure!(
            exe.ends_with(relative),
            "acknowledgment requires a packaged executable"
        );
        let mut root = exe;
        for _ in relative.components() {
            root.pop();
        }
        ensure!(
            root.parent() == workspace.parent()
                && paths::checked_file(&root, platform.marker_rel())?.is_some(),
            "acknowledgment workspace is not beside the installed release"
        );
        paths::absent(&ack.path)?;
        Ok(ack)
    }

    fn validate(&self) -> Result<(&Path, paths::WorkspaceGuard)> {
        ensure!(
            self.token.len() == 64 && self.token.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid startup acknowledgment token"
        );
        ensure!(
            self.path.is_absolute()
                && matches!(
                    self.path.file_name().and_then(|n| n.to_str()),
                    Some(READY_FILE | RECOVERY_FILE)
                ),
            "invalid startup acknowledgment filename"
        );
        let workspace = self
            .path
            .parent()
            .context("invalid startup acknowledgment workspace")?;
        let guard = paths::check_workspace(workspace)?;
        ensure!(
            fs::canonicalize(workspace)? == workspace,
            "startup workspace changed"
        );
        Ok((workspace, guard))
    }

    /// Tell the waiting updater that the native controller actually initialized.
    pub fn acknowledge(self) -> Result<()> {
        let (_, _guard) = self.validate()?;
        let mut file = paths::new_file(&self.path)?;
        file.write_all(self.token.as_bytes())?;
        file.sync_all()?;
        Ok(())
    }

    pub(super) fn pending(workspace: &Path, kind: AckKind) -> Result<Self> {
        let file = match kind {
            AckKind::Replacement => READY_FILE,
            AckKind::Recovery => RECOVERY_FILE,
        };
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("generate startup token: {e}"))?;
        let ack = Self {
            path: workspace.join(file),
            token: hex(&random),
        };
        ack.validate()?;
        paths::absent(&ack.path)?;
        Ok(ack)
    }

    pub(super) fn configure(&self, command: &mut Command) {
        command
            .env(ACK_PATH, &self.path)
            .env(ACK_TOKEN, &self.token);
    }

    pub(super) fn received(&self) -> Result<bool> {
        match fs::symlink_metadata(&self.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
            // A partially written readiness file is not yet an ack.
            Ok(_) => Ok(paths::read_small_file(&self.path, 64)? == self.token.as_bytes()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_fixed_ready_file_in_private_sibling_and_writes_once() {
        let temp = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temp.path()).unwrap();
        let platform = Platform::current().unwrap();
        let root = parent.join("installed.app");
        let exe = super::super::managed::tests::fixture(&root, platform, "1.0.0");
        let Some(workspace) = paths::workspace_fixture(&parent) else {
            return;
        };
        let pending = StartupAck::pending(workspace.path(), AckKind::Replacement).unwrap();
        let ready =
            StartupAck::for_controller(pending.path.clone(), pending.token.clone(), &exe).unwrap();
        assert!(!pending.received().unwrap());
        ready.acknowledge().unwrap();
        assert!(pending.received().unwrap());
        assert!(
            StartupAck::for_controller(pending.path.clone(), pending.token.clone(), &exe).is_err()
        );
        assert!(StartupAck::for_controller(
            workspace.path().join("ticket.json"),
            pending.token.clone(),
            &exe
        )
        .is_err());
        assert!(StartupAck::for_controller(
            workspace.path().join(RECOVERY_FILE),
            "invalid".into(),
            &exe
        )
        .is_err());
        let elsewhere = tempfile::tempdir().unwrap();
        let Some(remote) = paths::workspace_fixture(&fs::canonicalize(elsewhere.path()).unwrap())
        else {
            return;
        };
        assert!(StartupAck::for_controller(
            remote.path().join(RECOVERY_FILE),
            pending.token.clone(),
            &exe
        )
        .is_err());
    }

    #[test]
    fn acknowledgement_cannot_overwrite_an_existing_file() {
        let temp = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temp.path()).unwrap();
        let Some(workspace) = paths::workspace_fixture(&parent) else {
            return;
        };
        let pending = StartupAck::pending(workspace.path(), AckKind::Replacement).unwrap();
        let path = pending.path.clone();
        fs::write(&path, b"unexpected file").unwrap();
        assert!(pending.acknowledge().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"unexpected file");
    }
}
