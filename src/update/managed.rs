use super::{
    paths::{self, MAX_ENTRIES, MAX_EXPANDED, MAX_FILE, WORKSPACE_PREFIX},
    release::{hex, ArchiveIdentity, Version},
    Platform, ReleaseCandidate,
};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const MAX_MARKER: u64 = 256 * 1024;
pub(super) const ARCHIVE_FILE: &str = "release.archive";

#[derive(Clone, Debug)]
pub struct ManagedInstall {
    pub(super) root: PathBuf,
    pub(super) version: String,
    pub(super) platform: Platform,
}

impl ManagedInstall {
    pub fn detect(exe: &Path, version: &str) -> Result<Option<Self>> {
        let Some(platform) = Platform::current() else {
            return Ok(None);
        };
        let relative = Path::new(platform.main_rel());
        if !exe.ends_with(relative) {
            return Ok(None);
        }
        let mut root = exe.to_owned();
        for _ in relative.components() {
            if !root.pop() {
                return Ok(None);
            }
        }
        // Relative exe paths are supported too, but the root is always a
        // canonical, named directory (never a volume or file system root).
        if root.as_os_str().is_empty() {
            root = PathBuf::from(".");
        }
        if platform.is_mac() && root.extension().and_then(|v| v.to_str()) != Some("app") {
            return Ok(None);
        }
        if paths::checked_file(&root, platform.marker_rel())
            .map_err(detection_error)?
            .is_none()
        {
            // An updating worker moves the whole root. An executable that
            // vanished during detection must not start in manual mode.
            fs::symlink_metadata(exe).map_err(|e| detection_error(e.into()))?;
            return Ok(None);
        }
        let root = fs::canonicalize(root).map_err(|e| detection_error(e.into()))?;
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid managed install name")?;
        ensure!(paths::install_name(name), "invalid managed install name");
        let parent = root
            .parent()
            .context("managed installation cannot be a volume root")?;
        // Recovery copies are kept in our private workspaces. They are not
        // additional auto-updatable installations.
        if parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(WORKSPACE_PREFIX))
        {
            return Err(install_changed());
        }
        check_generation(&root, platform, version)?;
        let main = paths::checked_file(&root, platform.main_rel())
            .map_err(detection_error)?
            .ok_or_else(install_changed)?;
        ensure!(
            main == fs::canonicalize(exe).map_err(|e| detection_error(e.into()))?,
            "unexpected managed executable path"
        );
        if let Err(error) = validate_bundle(&root, platform, version) {
            // A swap may have happened between the generation check and
            // inventory validation. Return update-in-progress for that case.
            check_generation(&root, platform, version)?;
            return Err(detection_error(error));
        }
        Ok(Some(Self {
            root,
            version: version.into(),
            platform,
        }))
    }

    pub fn try_run_lock(&self) -> io::Result<File> {
        let file = self.open_lock(false)?;
        fs2::FileExt::try_lock_shared(&file)?;
        // An older executable may start during a completed directory swap.
        // Never allow it to use a different generation of the bundled helper.
        let marker = read_marker(&self.root, self.platform)
            .map_err(|error| io::Error::new(io::ErrorKind::WouldBlock, error.to_string()))?;
        if marker.version != self.version || marker.platform != self.platform {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "managed installation has changed",
            ));
        }
        Ok(file)
    }

    pub(super) fn open_lock(&self, worker: bool) -> io::Result<File> {
        // Canonical root paths identify the same install for each controller.
        // Keep the lock files outside both the old and replacement bundle and
        // never remove them while another process could still hold a handle.
        let name = self
            .root
            .file_name()
            .ok_or_else(|| io::Error::other("invalid install root"))?;
        let mut key = name
            .to_str()
            .ok_or_else(|| io::Error::other("invalid install name"))?
            .to_owned();
        // Windows and default macOS volumes are case-insensitive.
        if cfg!(any(windows, target_os = "macos")) {
            key = key.to_lowercase();
        }
        let digest = hex(&Sha256::digest(key.as_bytes()));
        let suffix = if worker { ".worker.lock" } else { ".lock" };
        let lock_path = self
            .root
            .parent()
            .ok_or_else(|| io::Error::other("invalid install parent"))?
            .join(format!(".overexile-{digest}{suffix}"));
        match fs::symlink_metadata(&lock_path) {
            Ok(metadata) if !paths::is_plain_file(&metadata) => {
                return Err(io::Error::other("install lock is not a plain file"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&lock_path)?;
        if !paths::is_plain_file(&file.metadata()?)
            || !paths::is_plain_file(&fs::symlink_metadata(lock_path)?)
        {
            return Err(io::Error::other("invalid install lock"));
        }
        Ok(file)
    }

    pub fn stage(&self, candidate: &ReleaseCandidate) -> Result<PreparedUpdate> {
        ensure!(
            candidate.platform == self.platform,
            "release is for a different platform"
        );
        ensure!(
            Version::parse(candidate.version()) > Version::parse(&self.version),
            "release is not newer"
        );
        validate_bundle(&self.root, self.platform, &self.version)?;
        let workspace =
            paths::private_workspace(self.root.parent().context("invalid install parent")?)?;
        let archive_path = workspace.path().join(ARCHIVE_FILE);
        let mut file = paths::new_file(&archive_path)?;
        let identity = candidate.download_into(&mut file)?;
        drop(file);
        PreparedUpdate::from_archive(
            self.clone(),
            candidate.version().to_owned(),
            workspace,
            identity,
        )
    }
}

fn install_changed() -> anyhow::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "managed installation changed during startup",
    )
    .into()
}

fn detection_error(error: anyhow::Error) -> anyhow::Error {
    if error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        install_changed()
    } else {
        error
    }
}

fn check_generation(root: &Path, platform: Platform, version: &str) -> Result<()> {
    let marker = read_marker(root, platform).map_err(detection_error)?;
    if marker.schema == 1
        && marker.platform == platform
        && Version::parse(&marker.version).is_some()
        && marker.version != version
    {
        return Err(install_changed());
    }
    Ok(())
}

#[derive(Debug)]
pub struct PreparedUpdate {
    pub(super) install: ManagedInstall,
    pub(super) version: String,
    pub(super) workspace: paths::Workspace,
    pub(super) identity: ArchiveIdentity,
    pub(super) staged_digest: String,
}

impl PreparedUpdate {
    fn from_archive(
        install: ManagedInstall,
        version: String,
        workspace: paths::Workspace,
        identity: ArchiveIdentity,
    ) -> Result<Self> {
        let platform = install.platform;
        let archive = workspace.path().join(ARCHIVE_FILE);
        paths::plain_file(&archive)?;
        identity.verify(&archive)?;
        let extracted = super::archive::extract(
            &archive,
            &workspace.path().join("extracted"),
            &version,
            platform,
        )?;
        validate_bundle(&extracted, platform, &version)?;
        let staged = workspace.path().join(platform.staged_name());
        paths::absent(&staged)?;
        fs::rename(&extracted, &staged)?;
        super::worker::validate_staged(&staged, workspace.path(), platform, &version)?;
        // Snapshot the verified release to detect any changes during the
        // version preflight or while a ready update is waiting for the user.
        let staged_digest = bundle_digest(&staged, platform, &version)?;
        super::worker::probe_versions(&staged, workspace.path(), platform, &version)?;
        ensure!(
            bundle_digest(&staged, platform, &version)? == staged_digest,
            "staged release changed during version check"
        );
        Ok(Self {
            install,
            version,
            workspace,
            identity,
            staged_digest,
        })
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn launch(self, args: &[String], data_dir: &Path) -> Result<()> {
        self.launch_for_game_window(args, data_dir, None)
    }

    /// Pass the controller's current game-window preference through the worker
    /// to the replacement process. It applies only to this relaunch.
    pub fn launch_for_game_window(
        self,
        args: &[String],
        data_dir: &Path,
        target: Option<crate::game::GameWindow>,
    ) -> Result<()> {
        super::worker::launch(self, args, data_dir, target)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    schema: u32,
    version: String,
    platform: Platform,
    files: Vec<String>,
}

fn read_marker(root: &Path, platform: Platform) -> Result<Marker> {
    let marker = paths::checked_file(root, platform.marker_rel())?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "release marker is missing"))?;
    serde_json::from_slice(&paths::read_small_file(&marker, MAX_MARKER)?)
        .context("invalid release marker")
}

/// A marker alone is not enough. The complete file list (and its implied
/// directories) must match the actual bundle exactly, with no linked files.
pub(super) fn validate_bundle(root: &Path, platform: Platform, version: &str) -> Result<()> {
    let marker = read_marker(root, platform)?;
    ensure!(
        marker.schema == 1
            && marker.platform == platform
            && marker.version == version
            && Version::parse(version).is_some(),
        "incompatible release marker"
    );
    ensure!(
        !marker.files.is_empty() && marker.files.len() < MAX_ENTRIES,
        "invalid release inventory length"
    );
    ensure!(
        marker.files.windows(2).all(|pair| pair[0] < pair[1]),
        "release inventory is not sorted and unique"
    );
    let mut files = BTreeSet::new();
    let mut directories = BTreeSet::new();
    let mut folded = BTreeSet::new();
    folded.insert(platform.marker_rel().to_ascii_lowercase());
    for file in &marker.files {
        paths::relative_path(file)?;
        ensure!(
            file != platform.marker_rel() && folded.insert(file.to_ascii_lowercase()),
            "duplicate release inventory path"
        );
        files.insert(file.clone());
    }
    for path in platform.required_paths() {
        ensure!(
            files.contains(*path),
            "required release file is absent: {path}"
        );
    }
    files.insert(platform.marker_rel().into());
    for file in &files {
        let mut relative = file.as_str();
        while let Some((parent, _)) = relative.rsplit_once('/') {
            ensure!(
                !files.contains(parent),
                "release inventory has a file/directory collision"
            );
            directories.insert(parent.to_owned());
            relative = parent;
        }
    }
    for directory in &directories {
        ensure!(
            folded.insert(directory.to_ascii_lowercase()),
            "release inventory has an aliased directory"
        );
    }
    let mut remaining = files;
    let mut size = 0u64;
    let mut entries = 0;
    walk_bundle(
        root,
        "",
        &directories,
        &mut remaining,
        &mut size,
        &mut entries,
    )?;
    ensure!(remaining.is_empty(), "release inventory files are missing");
    // Confirm the executable types without running anything from disk.
    expect_binary(&root.join(platform.main_rel()), platform, true)?;
    expect_binary(&root.join(platform.updater_rel()), platform, true)?;
    match platform {
        Platform::LinuxX86_64 => expect_binary(&root.join("overexile-kde-host"), platform, true)?,
        Platform::WindowsX86_64 => {
            expect_binary(&root.join("WebView2Loader.dll"), platform, false)?
        }
        _ => {}
    }
    Ok(())
}

fn walk_bundle(
    root: &Path,
    prefix: &str,
    directories: &BTreeSet<String>,
    files: &mut BTreeSet<String>,
    total: &mut u64,
    entries: &mut usize,
) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        *entries += 1;
        ensure!(
            *entries <= MAX_ENTRIES,
            "release inventory has too many entries"
        );
        let name = entry.file_name();
        let name = name.to_str().context("non-portable release name")?;
        let rel = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        paths::relative_path(&rel)?;
        let metadata = fs::symlink_metadata(entry.path())?;
        if paths::is_plain_dir(&metadata) {
            ensure!(
                directories.contains(&rel),
                "unexpected release directory: {rel}"
            );
            walk_bundle(&entry.path(), &rel, directories, files, total, entries)?;
        } else {
            ensure!(
                paths::is_plain_file(&metadata) && files.remove(&rel),
                "unexpected or linked release file: {rel}"
            );
            ensure!(metadata.len() <= MAX_FILE, "release file is too large");
            *total = total
                .checked_add(metadata.len())
                .context("release bundle size overflow")?;
            ensure!(*total <= MAX_EXPANDED, "release bundle is too large");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                ensure!(
                    metadata.permissions().mode() & 0o7000 == 0,
                    "unsafe release file permissions"
                );
            }
        }
    }
    Ok(())
}

fn expect_binary(path: &Path, platform: Platform, executable: bool) -> Result<()> {
    let metadata = paths::plain_file(path)?;
    #[cfg(unix)]
    if executable && platform != Platform::WindowsX86_64 {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            metadata.permissions().mode() & 0o100 != 0,
            "release executable lacks execute permission"
        );
    }
    #[cfg(not(unix))]
    let _ = executable;
    let mut file = File::open(path)?;
    let mut header = [0; 64];
    let valid = match platform {
        Platform::LinuxX86_64 => {
            file.read_exact(&mut header[..20])?;
            &header[..7] == b"\x7fELF\x02\x01\x01"
                && matches!(u16::from_le_bytes([header[16], header[17]]), 2 | 3)
                && u16::from_le_bytes([header[18], header[19]]) == 62
        }
        Platform::WindowsX86_64 => {
            file.read_exact(&mut header)?;
            let offset = u32::from_le_bytes(header[60..64].try_into().unwrap()) as u64;
            if &header[..2] != b"MZ" || offset > metadata.len().saturating_sub(6) {
                false
            } else {
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut header[..6])?;
                &header[..4] == b"PE\0\0" && u16::from_le_bytes([header[4], header[5]]) == 0x8664
            }
        }
        _ => {
            file.read_exact(&mut header[..8])?;
            let cpu = if platform == Platform::MacosArm64 {
                0x0100000C
            } else {
                0x01000007
            };
            &header[..4] == b"\xcf\xfa\xed\xfe"
                && u32::from_le_bytes(header[4..8].try_into().unwrap()) == cpu
        }
    };
    ensure!(
        valid,
        "incompatible native release binary: {}",
        path.display()
    );
    Ok(())
}

/// Include the marker, all file paths, complete contents and executable
/// permissions in the staged snapshot used by the worker.
pub(super) fn bundle_digest(root: &Path, platform: Platform, version: &str) -> Result<String> {
    validate_bundle(root, platform, version)?;
    let marker = read_marker(root, platform)?;
    let mut files = marker.files;
    files.push(platform.marker_rel().into());
    files.sort_unstable();
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    for name in files {
        let path = paths::checked_file(root, &name)?.context("staged release file missing")?;
        let metadata = paths::plain_file(&path)?;
        hasher.update((name.len() as u32).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(metadata.len().to_le_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            hasher.update((metadata.permissions().mode() & 0o7777).to_le_bytes());
        }
        let bytes = io::copy(&mut File::open(path)?.take(MAX_FILE + 1), &mut hasher)?;
        ensure!(
            bytes == metadata.len() && bytes <= MAX_FILE,
            "staged release file changed"
        );
        total += bytes;
        ensure!(total <= MAX_EXPANDED, "staged release is too large");
    }
    Ok(hex(&hasher.finalize()))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    /// Exercise the actual package format, not just synthetic bundle fixtures.
    /// The release workflow supplies its freshly built native archive.
    #[test]
    #[ignore = "requires a freshly packaged native release in OVEREXILE_RELEASE_ARCHIVE"]
    fn packaged_release_archive_is_valid_for_updater() {
        let archive = PathBuf::from(
            std::env::var_os("OVEREXILE_RELEASE_ARCHIVE")
                .expect("set OVEREXILE_RELEASE_ARCHIVE to a native release archive"),
        );
        let temp = tempfile::tempdir().unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let platform = Platform::current().unwrap();
        let root = super::super::archive::extract(
            &archive,
            &temp.path().join("extracted"),
            version,
            platform,
        )
        .expect("updater must accept the release packager's archive");
        super::super::worker::validate_staged(&root, temp.path(), platform, version)
            .expect("packaged installation must pass inventory and signature checks");
        let install = ManagedInstall::detect(&root.join(platform.main_rel()), version)
            .expect("detect extracted installation")
            .expect("release archive must create a managed installation");
        let _lock = install.try_run_lock().expect("lock extracted installation");
    }

    pub(in crate::update) fn write_native_header(
        path: &Path,
        platform: Platform,
        executable: bool,
    ) {
        let mut bytes = [0; 128];
        match platform {
            Platform::LinuxX86_64 => {
                bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
                bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
                bytes[18..20].copy_from_slice(&62u16.to_le_bytes());
            }
            Platform::WindowsX86_64 => {
                bytes[..2].copy_from_slice(b"MZ");
                bytes[60..64].copy_from_slice(&64u32.to_le_bytes());
                bytes[64..68].copy_from_slice(b"PE\0\0");
                bytes[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
            }
            Platform::MacosArm64 | Platform::MacosX86_64 => {
                bytes[..4].copy_from_slice(b"\xcf\xfa\xed\xfe");
                let cpu = if platform == Platform::MacosArm64 {
                    0x0100000Cu32
                } else {
                    0x01000007u32
                };
                bytes[4..8].copy_from_slice(&cpu.to_le_bytes());
            }
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                path,
                fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }),
            )
            .unwrap();
        }
    }

    pub(in crate::update) fn fixture(root: &Path, platform: Platform, version: &str) -> PathBuf {
        fs::create_dir(root).unwrap();
        let (main, executables, regular_files, marker) = match platform {
            Platform::LinuxX86_64 => (
                "overexile",
                vec!["overexile", "overexile-kde-host", "overexile-updater"],
                vec!["README.md"],
                "overexile-release.json",
            ),
            Platform::WindowsX86_64 => (
                "overexile.exe",
                vec!["overexile.exe", "overexile-updater.exe"],
                vec!["README.md", "WebView2Loader.dll"],
                "overexile-release.json",
            ),
            Platform::MacosArm64 | Platform::MacosX86_64 => (
                "Contents/MacOS/overexile",
                vec![
                    "Contents/MacOS/overexile",
                    "Contents/MacOS/overexile-updater",
                ],
                vec![
                    "Contents/Info.plist",
                    "Contents/_CodeSignature/CodeResources",
                ],
                "Contents/Resources/overexile-release.json",
            ),
        };
        for file in executables.iter().chain(regular_files.iter()) {
            let path = root.join(file);
            if executables.contains(file) || *file == "WebView2Loader.dll" {
                write_native_header(&path, platform, executables.contains(file));
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"packaged file").unwrap();
            }
        }
        let mut files: Vec<&str> = executables.into_iter().chain(regular_files).collect();
        files.sort_unstable();
        let marker = root.join(marker);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(
            marker,
            serde_json::to_vec(&json!({
                "schema": 1,
                "platform": platform.as_str(),
                "version": version,
                "files": files,
            }))
            .unwrap(),
        )
        .unwrap();
        root.join(main)
    }

    #[test]
    fn installs_require_a_marker_beside_the_running_main_executable() {
        let temp = tempfile::tempdir().unwrap();
        let platform = Platform::current().unwrap();
        let root = temp.path().join("example.app");
        let main = fixture(&root, platform, "1.0.0");
        assert!(ManagedInstall::detect(&main, "1.0.0").unwrap().is_some());
        let stale = ManagedInstall::detect(&main, "9.9.9").unwrap_err();
        assert_eq!(
            stale.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        let source = temp.path().join("target").join("debug");
        fs::create_dir_all(&source).unwrap();
        let unmarked = source.join(main.file_name().unwrap());
        fs::write(&unmarked, b"developer binary").unwrap();
        assert!(ManagedInstall::detect(&unmarked, "1.0.0")
            .unwrap()
            .is_none());
    }

    #[test]
    fn marker_and_exact_inventory_must_match_all_platform_bundles() {
        for platform in [
            Platform::LinuxX86_64,
            Platform::WindowsX86_64,
            Platform::MacosArm64,
            Platform::MacosX86_64,
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("release.app");
            fixture(&root, platform, "1.2.3");
            assert!(
                validate_bundle(&root, platform, "1.2.3").is_ok(),
                "{platform:?}"
            );
            assert!(validate_bundle(&root, platform, "1.2.4").is_err());
            fs::write(root.join("user-notes.txt"), b"not part of the bundle").unwrap();
            assert!(validate_bundle(&root, platform, "1.2.3").is_err());
        }
    }

    #[test]
    fn extra_empty_directory_and_missing_required_executable_disable_install() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("release");
        fixture(&root, Platform::LinuxX86_64, "1.0.0");
        fs::create_dir(root.join("my-empty-folder")).unwrap();
        assert!(validate_bundle(&root, Platform::LinuxX86_64, "1.0.0").is_err());
        fs::remove_dir(root.join("my-empty-folder")).unwrap();
        fs::remove_file(root.join("overexile-updater")).unwrap();
        assert!(validate_bundle(&root, Platform::LinuxX86_64, "1.0.0").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_listed_file_is_not_managed() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("release");
        fixture(&root, Platform::LinuxX86_64, "1.0.0");
        let outside = temp.path().join("private");
        fs::write(&outside, b"do not touch").unwrap();
        fs::remove_file(root.join("README.md")).unwrap();
        symlink(&outside, root.join("README.md")).unwrap();
        assert!(validate_bundle(&root, Platform::LinuxX86_64, "1.0.0").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"do not touch");
    }

    #[test]
    fn shared_run_locks_exclude_the_worker_without_stopping_other_instances() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("release.app");
        let platform = Platform::current().unwrap();
        let main = fixture(&root, platform, "1.0.0");
        let install = ManagedInstall::detect(&main, "1.0.0").unwrap().unwrap();
        let first = install.try_run_lock().unwrap();
        let second = install.try_run_lock().unwrap();
        let worker = install.open_lock(false).unwrap();
        assert!(fs2::FileExt::try_lock_exclusive(&worker).is_err());
        drop(first);
        assert!(fs2::FileExt::try_lock_exclusive(&worker).is_err());
        drop(second);
        // Other parallel tests may be between fork and exec with a
        // close-on-exec descriptor inherited for a moment.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match fs2::FileExt::try_lock_exclusive(&worker) {
                Ok(()) => break,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "exclusive lock did not become available"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        }
        assert!(install.try_run_lock().is_err());
        let another = temp.path().join("other.app");
        let main = fixture(&another, platform, "1.0.0");
        assert!(ManagedInstall::detect(&main, "1.0.0")
            .unwrap()
            .unwrap()
            .try_run_lock()
            .is_ok());
    }

    #[test]
    fn invalid_archive_checksum_never_extracts_or_touches_the_installed_root() {
        let temp = tempfile::tempdir().unwrap();
        let platform = Platform::current().unwrap();
        let root = temp.path().join("release.app");
        let main = fixture(&root, platform, "1.0.0");
        let install = ManagedInstall::detect(&main, "1.0.0").unwrap().unwrap();
        let Some(workspace) = paths::workspace_fixture(install.root.parent().unwrap()) else {
            validate_bundle(&root, platform, "1.0.0").unwrap();
            return;
        };
        let workspace_path = workspace.path().to_owned();
        fs::write(workspace_path.join(ARCHIVE_FILE), b"abc").unwrap();
        let identity = ArchiveIdentity {
            size: 3,
            sha256: "0".repeat(64),
        };
        let error =
            PreparedUpdate::from_archive(install, "2.0.0".into(), workspace, identity).unwrap_err();
        assert!(error.to_string().contains("checksum"));
        assert!(!workspace_path.exists());
        validate_bundle(&root, platform, "1.0.0").unwrap();
    }
}
