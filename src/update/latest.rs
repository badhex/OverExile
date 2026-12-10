//! Healthy managed releases available to older copies launched by this user.
use super::{managed::bundle_digest, paths, release::Version, ManagedInstall, Platform};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize)]
struct Entry {
    root: PathBuf,
    version: String,
    digest: String,
}

const MAX_REGISTRY_BYTES: u64 = 1024 * 1024;

fn registry_directory() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("user data directory is unavailable")?
        .join("overexile-launcher"))
}

fn registry_path(directory: &Path, platform: Platform) -> PathBuf {
    directory.join(format!("latest-{}.json", platform.as_str()))
}

fn read_entries(path: &Path) -> Result<Vec<Entry>> {
    match paths::read_small_file(path, MAX_REGISTRY_BYTES) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

fn locked_digest(root: &Path, platform: Platform, version: &str) -> Result<(File, String)> {
    ensure!(
        root.is_absolute()
            && !root.iter().any(|name| name
                .as_encoded_bytes()
                .starts_with(paths::WORKSPACE_PREFIX.as_bytes())),
        "expected an installed release outside an updater workspace"
    );
    let executable = root.join(platform.main_rel());
    let install =
        ManagedInstall::detect(&executable, version)?.context("unmarked release executable")?;
    ensure!(install.root == root, "managed release has moved");
    let run_lock = install.try_run_lock()?;
    let digest = bundle_digest(root, platform, version)?;
    Ok((run_lock, digest))
}

/// Publish a managed release after the caller has confirmed native startup.
pub fn remember(install: &ManagedInstall) -> Result<()> {
    remember_in(&registry_directory()?, install)
}

fn remember_in(directory: &Path, install: &ManagedInstall) -> Result<()> {
    ensure!(
        Some(install.platform) == Platform::current(),
        "foreign release platform"
    );
    let version = Version::parse(&install.version).context("invalid release version")?;
    let path = registry_path(directory, install.platform);
    // Do not rehash every native startup or replace a pinned digest. A lower
    // version at this root is eligible only if we already verified its bytes.
    let recorded = |entries: &[Entry]| {
        entries.iter().any(|entry| {
            entry.root == install.root
                && Version::parse(&entry.version).is_some_and(|v| v >= version)
        })
    };
    if recorded(&read_entries(&path)?) {
        return Ok(());
    }
    // A user can unpack a portable release directly into their data directory.
    // Creating even our lock file inside it would invalidate its exact inventory.
    let existing = directory
        .ancestors()
        .find(|dir| dir.exists())
        .context("missing registry parent")?;
    ensure!(
        !fs::canonicalize(existing)?.ancestors().any(|dir| {
            dir.join(install.platform.marker_rel()).is_file()
                && dir.join(install.platform.main_rel()).is_file()
        }),
        "user registry would modify a release bundle"
    );
    let (_run_lock, digest) = locked_digest(&install.root, install.platform, &install.version)?;
    fs::create_dir_all(directory)?;
    // Keep a separate, permanent lock inode as the registry itself is replaced.
    let lock_path = path.with_extension("lock");
    let lock = match paths::new_file(&lock_path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            paths::plain_file(&lock_path)?;
            File::options().read(true).write(true).open(lock_path)?
        }
        Err(error) => return Err(error.into()),
    };
    fs2::FileExt::lock_exclusive(&lock)?;
    let mut entries = read_entries(&path)?;
    if recorded(&entries) {
        return Ok(());
    }
    // The stable version sort retains publication order for equally new copies.
    entries.insert(
        0,
        Entry {
            root: install.root.clone(),
            version: install.version.clone(),
            digest,
        },
    );
    let temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(temporary.as_file(), &entries)?;
    ensure!(
        temporary.as_file().metadata()?.len() <= MAX_REGISTRY_BYTES,
        "too many registered installations"
    );
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

/// Try verified releases from newest to oldest. `Ok(false)` leaves startup to the current copy.
pub fn launch_newer(
    current_exe: &Path,
    version: &str,
    launch: impl FnMut(&Path) -> io::Result<()>,
) -> Result<bool> {
    launch_newer_in(&registry_directory()?, current_exe, version, launch)
}

fn launch_newer_in(
    directory: &Path,
    current_exe: &Path,
    version: &str,
    mut launch: impl FnMut(&Path) -> io::Result<()>,
) -> Result<bool> {
    let (Some(platform), Some(current_version)) = (Platform::current(), Version::parse(version))
    else {
        return Ok(false);
    };
    let mut entries = read_entries(&registry_path(directory, platform))?;
    entries.retain(|entry| Version::parse(&entry.version).is_some_and(|v| v > current_version));
    if entries.is_empty() {
        return Ok(false);
    }
    let current_exe = fs::canonicalize(current_exe)?;
    entries.sort_by_cached_key(|entry| Reverse(Version::parse(&entry.version)));
    for entry in entries {
        let executable = entry.root.join(platform.main_rel());
        if executable == current_exe {
            continue;
        }
        // Pin just this generation while verifying its bytes and asking the OS to launch it.
        let Ok((_run_lock, digest)) = locked_digest(&entry.root, platform, &entry.version) else {
            continue;
        };
        if digest != entry.digest {
            continue;
        }
        match launch(&executable) {
            Ok(()) => return Ok(true),
            Err(error) => eprintln!(
                "Could not launch OverExile at {} ({error}).",
                executable.display()
            ),
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::managed::tests::fixture;
    use std::{sync::Barrier, thread};

    fn release(parent: &Path, name: &str, version: &str) -> ManagedInstall {
        let platform = Platform::current().unwrap();
        let main = fixture(&parent.join(name), platform, version);
        ManagedInstall::detect(&main, version).unwrap().unwrap()
    }

    fn manual_exe(parent: &Path) -> PathBuf {
        let path = parent.join("older-manual-copy");
        fs::write(&path, b"older executable").unwrap();
        path
    }

    fn resolved(dir: &Path, current: &Path, version: &str) -> Option<PathBuf> {
        let mut selected = None;
        launch_newer_in(dir, current, version, |path| {
            selected = Some(path.to_owned());
            Ok(())
        })
        .unwrap();
        selected
    }

    #[test]
    fn launcher_state_lives_beside_the_default_planner_data() {
        let directory = registry_directory().unwrap();
        assert_eq!(
            directory,
            dirs::data_local_dir().unwrap().join("overexile-launcher")
        );
    }

    #[test]
    fn concurrent_publications_keep_the_highest_numeric_version_and_older_fallbacks() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let current = manual_exe(temp.path());
        assert!(resolved(&registry, &current, "1.0.0").is_none());
        assert!(!registry.exists());
        let builds: Vec<_> = (2..=11)
            .map(|minor| {
                release(
                    temp.path(),
                    &format!("release-{minor}.app"),
                    &format!("1.{minor}.0"),
                )
            })
            .collect();
        let barrier = Barrier::new(builds.len());
        thread::scope(|threads| {
            for build in &builds {
                threads.spawn(|| {
                    barrier.wait();
                    remember_in(&registry, build).unwrap();
                });
            }
        });
        // An older copy can finish native initialization after every newer one.
        remember_in(&registry, &builds[0]).unwrap();
        for build in builds.iter().rev() {
            let path = build.root.join(build.platform.main_rel());
            assert_eq!(resolved(&registry, &current, "1.0.0"), Some(path));
            assert!(resolved(&registry, &current, &build.version).is_none());
            fs::remove_dir_all(&build.root).unwrap();
        }
        assert!(resolved(&registry, &current, "1.0.0").is_none());
    }

    #[test]
    fn tampered_files_and_a_rolled_back_generation_do_not_replace_a_verified_digest() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let current = manual_exe(temp.path());
        let fallback = release(temp.path(), "portable.app", "1.1.0");
        let newest = release(temp.path(), "usual.app", "1.3.0");
        remember_in(&registry, &fallback).unwrap();
        remember_in(&registry, &newest).unwrap();
        let main = newest.root.join(newest.platform.main_rel());
        assert_eq!(resolved(&registry, &current, "1.0.0"), Some(main.clone()));
        // Replacing bytes after the header leaves a structurally valid bundle.
        let mut bytes = fs::read(&main).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&main, bytes).unwrap();
        assert!(ManagedInstall::detect(&main, &newest.version)
            .unwrap()
            .is_some());
        remember_in(&registry, &newest).unwrap();
        let good = fallback.root.join(fallback.platform.main_rel());
        assert_eq!(resolved(&registry, &current, "1.0.0"), Some(good.clone()));
        fs::remove_dir_all(&newest.root).unwrap();
        let restored = release(temp.path(), "usual.app", "1.2.0");
        remember_in(&registry, &restored).unwrap();
        assert_eq!(resolved(&registry, &current, "1.0.0"), Some(good));
    }

    #[test]
    fn rollback_to_exactly_the_former_healthy_release_at_the_same_path_is_available() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let current = manual_exe(temp.path());
        let former = release(temp.path(), "original.app", "1.1.0");
        remember_in(&registry, &former).unwrap();
        let retained = temp.path().join("retained");
        fs::rename(&former.root, &retained).unwrap();
        let replacement = release(temp.path(), "original.app", "2.0.0");
        remember_in(&registry, &replacement).unwrap();
        let main = former.root.join(former.platform.main_rel());
        assert_eq!(resolved(&registry, &current, "1.1.0"), Some(main.clone()));
        fs::remove_dir_all(&replacement.root).unwrap();
        fs::rename(retained, &former.root).unwrap();
        assert_eq!(resolved(&registry, &current, "1.0.0"), Some(main));
        assert!(resolved(&registry, &current, "1.1.0").is_none());
    }

    #[test]
    fn a_failed_launch_retries_healthy_alternatives_before_returning_to_the_current_copy() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let current = manual_exe(temp.path());
        let mut paths = Vec::new();
        for patch in 1..=3 {
            let build = release(
                temp.path(),
                &format!("release-{patch}.app"),
                &format!("1.0.{patch}"),
            );
            remember_in(&registry, &build).unwrap();
            paths.push(build.root.join(build.platform.main_rel()));
        }
        let mut attempts = Vec::new();
        let forwarded = launch_newer_in(&registry, &current, "1.0.0", |path| {
            attempts.push(path.to_owned());
            if path == paths[1] {
                Ok(())
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        })
        .unwrap();
        assert!(forwarded);
        assert_eq!(attempts, [paths[2].clone(), paths[1].clone()]);

        attempts.clear();
        let forwarded = launch_newer_in(&registry, &current, "1.0.0", |path| {
            attempts.push(path.to_owned());
            if path == paths[2] {
                // This fallback changes after the newest candidate has been verified.
                let mut bytes = fs::read(&paths[1])?;
                *bytes.last_mut().unwrap() ^= 1;
                fs::write(&paths[1], bytes)?;
            }
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .unwrap();
        assert!(!forwarded);
        assert_eq!(attempts, [paths[2].clone(), paths[0].clone()]);
    }

    #[test]
    fn recording_keeps_the_release_inventory_intact_when_it_contains_the_data_directory() {
        let temp = tempfile::tempdir().unwrap();
        let build = release(temp.path(), "portable.app", "1.0.1");
        let other = release(temp.path(), "other.app", "1.0.2");
        for directory in [build.root.clone(), build.root.join("data/overexile")] {
            assert!(remember_in(&directory, &build).is_err());
            assert!(remember_in(&directory, &other).is_err());
            let executable = build.root.join(build.platform.main_rel());
            assert!(ManagedInstall::detect(&executable, &build.version)
                .unwrap()
                .is_some());
        }
    }

    #[test]
    fn latest_publication_at_the_same_version_holds_the_run_lock_and_falls_back_when_busy() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let current = manual_exe(temp.path());
        let first = release(temp.path(), "first.app", "1.0.1");
        let second = release(temp.path(), "second.app", "1.0.1");
        remember_in(&registry, &first).unwrap();
        remember_in(&registry, &second).unwrap();
        let exclusive = second.open_lock(false).unwrap();
        assert!(launch_newer_in(&registry, &current, "1.0.0", |path| {
            assert_eq!(path, second.root.join(second.platform.main_rel()));
            assert!(fs2::FileExt::try_lock_exclusive(&exclusive).is_err());
            Ok(())
        })
        .unwrap());
        // Parallel tests can briefly inherit the shared descriptor between fork and exec.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while let Err(error) = fs2::FileExt::try_lock_exclusive(&exclusive) {
            assert!(
                (error.kind() == io::ErrorKind::WouldBlock
                    || error.raw_os_error() == fs2::lock_contended_error().raw_os_error())
                    && std::time::Instant::now() < deadline,
                "could not acquire the released target lock: {error}"
            );
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            resolved(&registry, &current, "1.0.0"),
            Some(first.root.join(first.platform.main_rel()))
        );
    }

    #[test]
    fn workspace_copies_unmarked_binaries_and_foreign_bundles_cannot_be_published() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let platform = Platform::current().unwrap();
        let workspace = temp
            .path()
            .join(".overexile-update-diagnostic")
            .join("retained");
        fs::create_dir_all(&workspace).unwrap();
        let backup = release(&workspace, "previous.app", "9.0.0");
        assert!(remember_in(&registry, &backup).is_err());
        let source = temp.path().join("source.app");
        let exe = source.join(platform.main_rel());
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(exe, b"local development build").unwrap();
        assert!(remember_in(
            &registry,
            &ManagedInstall {
                root: source,
                platform,
                version: "9.0.0".into()
            }
        )
        .is_err());
        let foreign = if platform == Platform::LinuxX86_64 {
            Platform::WindowsX86_64
        } else {
            Platform::LinuxX86_64
        };
        let root = temp.path().join("foreign.app");
        fixture(&root, foreign, "9.0.0");
        assert!(remember_in(
            &registry,
            &ManagedInstall {
                root,
                platform: foreign,
                version: "9.0.0".into()
            }
        )
        .is_err());
        assert!(!registry.exists());
    }

    #[cfg(unix)]
    #[test]
    fn canonical_current_executable_cannot_redirect_to_itself_or_through_a_moved_root() {
        let temp = tempfile::tempdir().unwrap();
        let registry = temp.path().join("registry");
        let build = release(temp.path(), "current.app", "1.0.1");
        remember_in(&registry, &build).unwrap();
        let current = manual_exe(temp.path());
        let exe = build.root.join(build.platform.main_rel());
        assert_eq!(resolved(&registry, &current, "1.0.0"), Some(exe.clone()));
        let alias = temp.path().join("launch-shortcut");
        std::os::unix::fs::symlink(&exe, &alias).unwrap();
        assert!(resolved(&registry, &alias, "1.0.0").is_none());
        let elsewhere = temp.path().join("moved.app");
        fs::rename(&build.root, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &build.root).unwrap();
        assert!(resolved(&registry, &current, "1.0.0").is_none());
    }
}
