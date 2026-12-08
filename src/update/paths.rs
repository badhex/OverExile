//! Path and file-type rules shared by the package reader and bundle validator.
use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) const MAX_ENTRIES: usize = 8192;
pub(super) const MAX_FILE: u64 = 128 * 1024 * 1024;
pub(super) const MAX_EXPANDED: u64 = 256 * 1024 * 1024;
const MAX_RELATIVE_PATH: usize = 1024;
pub(super) const WORKSPACE_PREFIX: &str = ".overexile-update-";

/// Release paths are ASCII, slash-separated portable names. Disallow aliases
/// (including Windows device names, ADS, and case-only duplicates elsewhere),
/// path normalization, and excessive lengths/depth.
pub(super) fn relative_path(name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty() && name.len() <= MAX_RELATIVE_PATH,
        "invalid release path length"
    );
    let mut path = PathBuf::new();
    let mut components = 0;
    for part in name.split('/') {
        components += 1;
        ensure!(components <= 32, "release path too deep");
        ensure!(
            !part.is_empty()
                && part.len() <= 255
                && part != "."
                && part != ".."
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                && !reserved_windows_name(part),
            "invalid portable release path {name:?}"
        );
        path.push(part);
    }
    Ok(path)
}

fn reserved_windows_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'0'..=b'9'))
}

pub(super) fn install_name(name: &str) -> bool {
    // The user can rename their extracted directory (including spaces or
    // Unicode), but the ticket can identify exactly one sibling directory.
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with(WORKSPACE_PREFIX)
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:<>\"|?*".contains(c))
        && !reserved_windows_name(name)
}

fn reparse_point(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points must also not be traversed.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(super) fn is_plain_dir(metadata: &Metadata) -> bool {
    metadata.is_dir() && !reparse_point(metadata)
}

pub(super) fn is_plain_file(metadata: &Metadata) -> bool {
    if !metadata.is_file() || reparse_point(metadata) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // A managed bundle is self-contained and does not link user files.
        if metadata.nlink() != 1 {
            return false;
        }
    }
    true
}

pub(super) fn plain_dir(path: &Path) -> Result<()> {
    ensure!(
        is_plain_dir(&fs::symlink_metadata(path)?),
        "not a plain directory: {}",
        path.display()
    );
    Ok(())
}

pub(super) fn plain_file(path: &Path) -> Result<Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        is_plain_file(&metadata),
        "not a plain file: {}",
        path.display()
    );
    Ok(metadata)
}

pub(super) fn absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
        Ok(_) => anyhow::bail!("refusing to overwrite {}", path.display()),
    }
}

/// Do not follow links in intermediate directories on the way to a marker or
/// binary. An absent marker is the expected state of a development build.
pub(super) fn checked_file(root: &Path, relative: &str) -> Result<Option<PathBuf>> {
    let path = relative_path(relative)?;
    plain_dir(root)?;
    let mut current = root.to_owned();
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        current.push(component);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if components.peek().is_some() {
            ensure!(
                is_plain_dir(&metadata),
                "linked or invalid bundle directory"
            );
        } else {
            ensure!(is_plain_file(&metadata), "linked or invalid bundle file");
        }
    }
    Ok(Some(current))
}

pub(super) fn read_small_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = plain_file(path)?;
    ensure!(metadata.len() <= limit, "metadata file exceeds size limit");
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "metadata file exceeds size limit"
    );
    Ok(bytes)
}

pub(super) fn new_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(windows)]
#[path = "workspace_windows.rs"]
mod workspace_windows;

#[cfg(windows)]
pub(super) type WorkspaceGuard = File;
#[cfg(not(windows))]
#[derive(Debug)]
pub(super) struct WorkspaceGuard;

/// Owns the cleanup of a private, randomly named sibling directory. Windows
/// keeps a verified directory handle open without delete sharing so another
/// user with permissions on its parent cannot rename it during staging.
#[derive(Debug)]
pub(super) struct Workspace {
    path: PathBuf,
    guard: Option<WorkspaceGuard>,
    cleanup: bool,
}

impl Workspace {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn keep(mut self) {
        self.cleanup = false;
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Windows must close the no-delete-sharing handle before removal.
        drop(self.guard.take());
        if self.cleanup && check_workspace(&self.path).is_ok() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) fn private_workspace(parent: &Path) -> Result<Workspace> {
    #[cfg(windows)]
    let path = workspace_windows::create(parent)?;
    #[cfg(not(windows))]
    let path = {
        let mut builder = tempfile::Builder::new();
        builder.prefix(WORKSPACE_PREFIX).rand_bytes(16);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        builder
            .tempdir_in(parent)
            .context("cannot create sibling update workspace")?
            .keep()
    };
    // No archive, ticket or executable is written until this verification
    // succeeds. If the filesystem cannot preserve a private ACL, fail closed.
    let guard = match check_workspace(&path) {
        Ok(guard) => guard,
        Err(error) => {
            let _ = fs::remove_dir(&path);
            return Err(error);
        }
    };
    Ok(Workspace {
        path,
        guard: Some(guard),
        cleanup: true,
    })
}

pub(super) fn check_workspace(path: &Path) -> Result<WorkspaceGuard> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(is_plain_dir(&metadata), "invalid update workspace");
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("invalid workspace name")?;
    let suffix = name
        .strip_prefix(WORKSPACE_PREFIX)
        .context("invalid update workspace name")?;
    ensure!(
        suffix.len() == 16 && suffix.bytes().all(|b| b.is_ascii_alphanumeric()),
        "invalid update workspace name"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            metadata.permissions().mode() & 0o077 == 0,
            "update workspace is not private"
        );
    }
    #[cfg(windows)]
    return workspace_windows::verified_handle(path);
    #[cfg(not(windows))]
    Ok(WorkspaceGuard)
}

pub(super) fn set_file_mode(path: &Path, executable: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
        )?;
    }
    #[cfg(not(unix))]
    let _ = (path, executable);
    Ok(())
}

// Native Windows CI always requires a real protected DACL. Explicit Wine
// compatibility tests instead verify that staging fails closed when the
// compatibility layer strips the DACL protection bit. The production
// updater never consults this test-only environment flag.
#[cfg(test)]
pub(super) fn workspace_fixture(parent: &Path) -> Option<Workspace> {
    #[cfg(windows)]
    let before: std::collections::BTreeSet<_> = fs::read_dir(parent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    match private_workspace(parent) {
        Ok(workspace) => Some(workspace),
        Err(error) => {
            #[cfg(windows)]
            if std::env::var("OVEREXILE_TEST_WINE_COMPAT").as_deref() == Ok("1") {
                assert!(
                    error.to_string().contains("DACL is not protected"),
                    "unexpected Wine privacy failure: {error:#}"
                );
                let after: std::collections::BTreeSet<_> = fs::read_dir(parent)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .collect();
                assert_eq!(
                    before, after,
                    "failed private workspace must leave no staged data"
                );
                eprintln!("Wine compatibility: verified fail-closed; native private-workspace fixture unavailable ({error:#})");
                return None;
            }
            panic!("cannot create private update fixture: {error:#}");
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn workspace_acl_is_private_and_inheritance_is_not_enough() {
        let temporary = tempfile::tempdir().unwrap();
        let parent = fs::canonicalize(temporary.path()).unwrap();
        let workspace = workspace_fixture(&parent);
        let ordinary = parent.join(format!("{WORKSPACE_PREFIX}0123456789abcdef"));
        fs::create_dir(&ordinary).unwrap();
        assert!(
            check_workspace(&ordinary).is_err(),
            "inherited parent ACL must not qualify as private"
        );
        // If Wine dropped protection, workspace_fixture has already
        // verified that *no* staging happened. The native case must prove
        // both the owner-only ACL and the retained no-delete handle.
        if let Some(workspace) = workspace {
            assert!(check_workspace(workspace.path()).is_ok());
            let moved = parent.join("cannot-move-active-workspace");
            assert!(fs::rename(workspace.path(), &moved).is_err());
        }
    }
}
