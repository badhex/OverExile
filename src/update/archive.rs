//! Bounded manual extraction. Never invoke an external unpacker or allow
//! archive paths, file types, permissions or metadata to write outside the
//! private update workspace.
use super::{
    paths::{self, MAX_ENTRIES, MAX_EXPANDED, MAX_FILE},
    release::{archive_wrapper, MAX_ARCHIVE},
    Platform,
};
use anyhow::{ensure, Context, Result};
use flate2::read::MultiGzDecoder;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub(super) fn extract(
    archive: &Path,
    destination: &Path,
    version: &str,
    platform: Platform,
) -> Result<PathBuf> {
    let metadata = paths::plain_file(archive)?;
    ensure!(
        (1..=MAX_ARCHIVE).contains(&metadata.len()),
        "invalid release archive size"
    );
    fs::create_dir(destination)?;
    let wrapper = archive_wrapper(version, platform);
    let mut extractor = Extractor {
        root: destination,
        wrapper: &wrapper,
        platform,
        names: BTreeMap::new(),
        expanded: 0,
    };
    let file = File::open(archive)?;
    if platform == Platform::LinuxX86_64 {
        extract_tar(file, &mut extractor)?;
    } else {
        extract_zip(file, &mut extractor)?;
    }
    let wrapper = destination.join(&wrapper);
    if platform.is_mac() {
        // A ditto archive may wrap an application alongside documentation
        // and AppleDouble entries; never install anything except that app.
        let direct = destination.join("OverExile.app");
        let wrapped = wrapper.join("OverExile.app");
        let direct_exists = direct.exists();
        let wrapped_exists = wrapped.exists();
        ensure!(
            direct_exists != wrapped_exists,
            "expected exactly one macOS application bundle"
        );
        let bundle = if direct_exists { direct } else { wrapped };
        paths::plain_dir(&bundle)?;
        Ok(bundle)
    } else {
        paths::plain_dir(&wrapper)?;
        Ok(wrapper)
    }
}

fn extract_tar(file: File, extractor: &mut Extractor<'_>) -> Result<()> {
    // Count headers and padding as well as file bytes, including the final
    // zero records. This bounds decompression even for malformed GZIP data.
    let max_stream = MAX_EXPANDED + MAX_ENTRIES as u64 * 1024 + 1024 * 1024;
    let mut stream = MultiGzDecoder::new(file).take(max_stream + 1);
    {
        let mut archive = tar::Archive::new(&mut stream);
        // Our packager uses USTAR. Raw iteration prevents any PAX, GNU sparse
        // or long-name metadata from being interpreted before our checks.
        for entry in archive.entries()?.raw(true) {
            let mut entry = entry?;
            let kind = entry.header().entry_type();
            ensure!(
                kind.is_file() || kind.is_dir(),
                "unsupported TAR entry type"
            );
            let mode = entry.header().mode()?;
            let size = entry.size();
            let name = std::str::from_utf8(&entry.path_bytes())?.to_owned();
            extractor.entry(&name, kind.is_dir(), mode, size, &mut entry)?;
        }
    }
    // Require the end-of-archive zero records and consume the GZIP footer.
    // A second archive or extra hidden nonzero data is not a valid release.
    let mut zeros = 0u64;
    let mut buffer = [0; 8192];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        ensure!(
            buffer[..count].iter().all(|byte| *byte == 0),
            "unexpected data after TAR archive"
        );
        zeros += count as u64;
    }
    ensure!(
        stream.limit() > 0 && zeros >= 512 && zeros % 512 == 0,
        "invalid or oversized TAR ending"
    );
    Ok(())
}

// Release ZIPs are ordinary, single-disk ZIP32 archives without comments.
// Check the directory's byte and entry counts before letting the ZIP parser
// allocate metadata. Our small release archives never need ZIP64.
fn check_zip_directory(file: &mut File) -> Result<usize> {
    let length = file.metadata()?.len();
    ensure!(length >= 22, "truncated ZIP archive");
    file.seek(SeekFrom::End(-22))?;
    let mut end = [0; 22];
    file.read_exact(&mut end)?;
    let u16_at = |offset| u16::from_le_bytes([end[offset], end[offset + 1]]);
    let u32_at = |offset| u32::from_le_bytes(end[offset..offset + 4].try_into().unwrap());
    ensure!(
        &end[..4] == b"PK\x05\x06"
            && u16_at(4) == 0
            && u16_at(6) == 0
            && u16_at(8) == u16_at(10)
            && u16_at(20) == 0,
        "unsupported or invalid ZIP directory"
    );
    let count = usize::from(u16_at(10));
    let size = u64::from(u32_at(12));
    let start = u64::from(u32_at(16));
    ensure!(
        (1..=MAX_ENTRIES).contains(&count)
            && size >= count as u64 * 46
            && size <= 16 * 1024 * 1024
            && start + size == length - 22,
        "ZIP directory exceeds limits"
    );
    file.seek(SeekFrom::Start(start))?;
    let mut position = start;
    for _ in 0..count {
        let mut header = [0; 46];
        ensure!(position + 46 <= start + size, "invalid ZIP directory size");
        file.read_exact(&mut header)?;
        ensure!(&header[..4] == b"PK\x01\x02", "invalid ZIP directory entry");
        let u16_at = |offset| u16::from_le_bytes([header[offset], header[offset + 1]]);
        let extra = u64::from(u16_at(28)) + u64::from(u16_at(30)) + u64::from(u16_at(32));
        ensure!(u16_at(34) == 0, "multi-disk ZIP entries are not supported");
        position += 46 + extra;
        ensure!(
            position <= start + size,
            "invalid ZIP directory entry length"
        );
        file.seek(SeekFrom::Start(position))?;
    }
    ensure!(
        position == start + size,
        "unexpected ZIP directory contents"
    );
    file.rewind()?;
    Ok(count)
}

fn extract_zip(mut file: File, extractor: &mut Extractor<'_>) -> Result<()> {
    let count = check_zip_directory(&mut file)?;
    let mut archive = zip::ZipArchive::new(file)?;
    ensure!(
        archive.len() == count,
        "duplicate or missing ZIP archive entries"
    );
    // Reject disagreement between local and central headers, duplicate
    // names, overlapping data ranges and unlisted local file headers.
    archive.validate_header_consistency()?;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        let name = std::str::from_utf8(file.name_raw())?.to_owned();
        let directory = file.is_dir();
        let mode = file.unix_mode().unwrap_or(0);
        let kind = mode & 0o170000;
        ensure!(
            !file.encrypted()
                && !file.is_symlink()
                && (kind == 0 || kind == if directory { 0o040000 } else { 0o100000 }),
            "unsupported ZIP entry type"
        );
        ensure!(
            matches!(
                file.compression(),
                zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
            ),
            "unsupported ZIP compression"
        );
        let size = file.size();
        extractor.entry(&name, directory, mode, size, &mut file)?;
    }
    Ok(())
}

struct Name {
    spelling: String,
    directory: bool,
    explicit: bool,
}

struct Extractor<'a> {
    root: &'a Path,
    wrapper: &'a str,
    platform: Platform,
    // Also track implied directories and case-folded paths so a ZIP that
    // omits directory records cannot hide duplicates on a different OS.
    names: BTreeMap<String, Name>,
    expanded: u64,
}

impl Extractor<'_> {
    fn entry(
        &mut self,
        name: &str,
        directory: bool,
        mode: u32,
        size: u64,
        reader: &mut impl Read,
    ) -> Result<()> {
        let name = if directory {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        let relative = paths::relative_path(name)?;
        self.check_layout(name, directory)?;
        ensure!(
            size <= MAX_FILE && (!directory || size == 0),
            "invalid release entry size"
        );
        self.expanded = self
            .expanded
            .checked_add(size)
            .context("archive size overflow")?;
        ensure!(
            self.expanded <= MAX_EXPANDED,
            "expanded release is too large"
        );

        let mut components = name.split('/').peekable();
        let mut prefix = String::new();
        while let Some(component) = components.next() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(component);
            let explicit = components.peek().is_none();
            let directory = !explicit || directory;
            let key = prefix.to_ascii_lowercase();
            if let Some(existing) = self.names.get_mut(&key) {
                ensure!(
                    existing.spelling == prefix
                        && existing.directory == directory
                        && (!explicit || !existing.explicit),
                    "duplicate or conflicting archive path: {prefix}"
                );
                existing.explicit |= explicit;
            } else {
                ensure!(
                    self.names.len() < MAX_ENTRIES,
                    "archive has too many entries"
                );
                self.names.insert(
                    key,
                    Name {
                        spelling: prefix.clone(),
                        directory,
                        explicit,
                    },
                );
                if directory {
                    let builder = fs::DirBuilder::new();
                    #[cfg(unix)]
                    let builder = {
                        use std::os::unix::fs::DirBuilderExt;
                        let mut builder = builder;
                        builder.mode(0o755);
                        builder
                    };
                    builder.create(self.root.join(paths::relative_path(&prefix)?))?;
                }
            }
        }

        let path = self.root.join(relative);
        let actual = if directory {
            io::copy(&mut reader.take(1), &mut io::sink())?
        } else {
            let mut file = paths::new_file(&path)?;
            let bytes = io::copy(&mut reader.take(size + 1), &mut file)?;
            file.sync_all()?;
            drop(file);
            // Preserve executable bits, but never restore special/privileged
            // modes, ownership, xattrs, hard links or device attributes.
            paths::set_file_mode(&path, mode & 0o111 != 0)?;
            bytes
        };
        ensure!(actual == size, "release entry data length mismatch");
        Ok(())
    }

    fn check_layout(&self, name: &str, directory: bool) -> Result<()> {
        let mut components = name.split('/');
        let first = components.next().expect("checked relative name");
        let second = components.next();
        if first == self.wrapper {
            if self.platform.is_mac() {
                match second {
                    None => ensure!(directory, "release wrapper is not a directory"),
                    Some("OverExile.app" | "browser-import") => {
                        ensure!(
                            components.next().is_some() || directory,
                            "invalid macOS wrapper directory"
                        );
                    }
                    Some("README.md" | "LICENSE" | "RUNTIME.md") => {
                        ensure!(
                            components.next().is_none() && !directory,
                            "invalid macOS wrapper document"
                        );
                    }
                    Some(folder @ ("docs" | "assets")) => {
                        // The packager includes an offline README and its
                        // public guides/branding beside the signed app.
                        // Admit only those exact files, never additional
                        // code or arbitrary trees outside the bundle.
                        match components.next() {
                            None => ensure!(directory, "invalid macOS public document folder"),
                            Some(file) => ensure!(
                                matches!(
                                    (folder, file),
                                    ("docs", "development.md" | "user-guide.md")
                                        | (
                                            "assets",
                                            "README.md"
                                                | "overexile-icon.svg"
                                                | "overexile-banner.svg"
                                                | "buy-me-a-coffee.png"
                                                | "overexile-live-node-power.png"
                                        )
                                ) && components.next().is_none()
                                    && !directory,
                                "unexpected public document outside macOS application bundle"
                            ),
                        }
                    }
                    _ => anyhow::bail!("unexpected file outside macOS application bundle"),
                }
            } else {
                ensure!(
                    second.is_some() || directory,
                    "release wrapper is not a directory"
                );
            }
        } else if self.platform.is_mac() && first == "OverExile.app" {
            ensure!(second.is_some() || directory, "invalid application bundle");
        } else if self.platform.is_mac() && first == "__MACOSX" {
            // ditto stores AppleDouble metadata outside the application; it
            // has no authority to create files under the installed app.
            let root_double = format!("._{}", self.wrapper);
            ensure!(
                second.is_none()
                    || second == Some(self.wrapper)
                    || second == Some("OverExile.app")
                    || (second == Some(&root_double) || second == Some("._OverExile.app"))
                        && !directory
                        && components.next().is_none(),
                "unexpected AppleDouble path"
            );
            ensure!(
                directory
                    || name
                        .rsplit('/')
                        .next()
                        .is_some_and(|part| part.starts_with("._")),
                "unexpected file in AppleDouble metadata"
            );
        } else {
            anyhow::bail!("unexpected release archive root");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::managed::{tests::fixture, validate_bundle};
    use flate2::{write::GzEncoder, Compression};
    use std::{
        fs::{self, File},
        io::{self, Write},
    };
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn tar_entry(
        tar: &mut tar::Builder<GzEncoder<File>>,
        name: &str,
        kind: tar::EntryType,
        bytes: &[u8],
    ) {
        let mut header = tar::Header::new_ustar();
        // Write fixture names literally, including invalid paths the TAR
        // writer otherwise protects callers from creating.
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_mode(0o755);
        header.set_entry_type(kind);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        tar.append(&header, bytes).unwrap();
    }

    fn make_tar(path: &Path, entries: &[(&str, tar::EntryType, &[u8])]) {
        let encoder = GzEncoder::new(File::create(path).unwrap(), Compression::fast());
        let mut tar = tar::Builder::new(encoder);
        for (name, kind, bytes) in entries {
            tar_entry(&mut tar, name, *kind, bytes);
        }
        tar.into_inner().unwrap().finish().unwrap();
    }

    fn zip_folder(source: &Path, prefix: &str, writer: &mut ZipWriter<File>) {
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}/{}", entry.file_name().to_str().unwrap());
            if entry.file_type().unwrap().is_dir() {
                zip_folder(&entry.path(), &name, writer);
            } else {
                writer
                    .start_file(
                        name,
                        SimpleFileOptions::default()
                            .unix_permissions(0o755)
                            .compression_method(zip::CompressionMethod::Deflated),
                    )
                    .unwrap();
                io::copy(&mut File::open(entry.path()).unwrap(), writer).unwrap();
            }
        }
    }

    #[test]
    fn extracts_whole_linux_bundle_from_ustar() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        fixture(&source, Platform::LinuxX86_64, "2.0.0");
        let archive = temp.path().join("release.tar.gz");
        let encoder = GzEncoder::new(File::create(&archive).unwrap(), Compression::fast());
        let mut tar = tar::Builder::new(encoder);
        tar.append_dir_all("overexile-v2.0.0-linux-x86_64", &source)
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let root = extract(
            &archive,
            &temp.path().join("extract"),
            "2.0.0",
            Platform::LinuxX86_64,
        )
        .unwrap();
        validate_bundle(&root, Platform::LinuxX86_64, "2.0.0").unwrap();
        assert_eq!(fs::read(root.join("README.md")).unwrap(), b"packaged file");
    }

    #[test]
    fn extracts_windows_zip_and_only_mac_app_not_appledouble_wrapper() {
        for platform in [
            Platform::WindowsX86_64,
            Platform::MacosArm64,
            Platform::MacosX86_64,
        ] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("source");
            fixture(&source, platform, "2.0.0");
            let archive = temp.path().join("release.zip");
            let mut writer = ZipWriter::new(File::create(&archive).unwrap());
            let wrapper = format!("overexile-v2.0.0-{}", platform.as_str());
            let prefix = if platform.is_mac() {
                format!("{wrapper}/OverExile.app")
            } else {
                wrapper.clone()
            };
            zip_folder(&source, &prefix, &mut writer);
            if platform.is_mac() {
                // The release packager includes these public files beside
                // the signed app so its README works offline. Exercise both
                // explicit directory records (ditto) and implied directories.
                writer
                    .add_directory(format!("{wrapper}/docs/"), SimpleFileOptions::default())
                    .unwrap();
                for name in [
                    "README.md",
                    "LICENSE",
                    "RUNTIME.md",
                    "docs/development.md",
                    "docs/user-guide.md",
                    "assets/README.md",
                    "assets/overexile-icon.svg",
                    "assets/overexile-banner.svg",
                    "assets/buy-me-a-coffee.png",
                    "assets/overexile-live-node-power.png",
                    "browser-import/README.md",
                ] {
                    writer
                        .start_file(format!("{wrapper}/{name}"), SimpleFileOptions::default())
                        .unwrap();
                    writer.write_all(b"external public document").unwrap();
                }
                writer
                    .start_file(
                        format!("__MACOSX/{wrapper}/._README.md"),
                        SimpleFileOptions::default(),
                    )
                    .unwrap();
                writer.write_all(b"AppleDouble metadata").unwrap();
            }
            writer.finish().unwrap();
            let root = extract(&archive, &temp.path().join("extract"), "2.0.0", platform).unwrap();
            validate_bundle(&root, platform, "2.0.0").unwrap();
            assert_eq!(
                root.file_name().unwrap().to_str().unwrap(),
                if platform.is_mac() {
                    "OverExile.app"
                } else {
                    &wrapper
                }
            );
            if platform.is_mac() {
                assert!(!root.join("README.md").exists());
                assert!(!root.join("assets").exists());
                assert_eq!(
                    fs::read(root.parent().unwrap().join("docs/user-guide.md")).unwrap(),
                    b"external public document"
                );
            }
        }
    }

    #[test]
    fn mac_wrapper_public_folders_only_admit_known_document_files() {
        let temp = tempfile::tempdir().unwrap();
        let wrapper = "overexile-v2.0.0-macos-arm64";
        let extractor = Extractor {
            root: temp.path(),
            wrapper,
            platform: Platform::MacosArm64,
            names: BTreeMap::new(),
            expanded: 0,
        };
        for (name, directory) in [
            ("docs/unlisted.md", false),
            ("assets/unlisted.png", false),
            ("docs", false),
            ("assets", false),
            ("docs/user-guide.md", true),
            ("assets/README.md", true),
        ] {
            assert!(
                extractor
                    .check_layout(&format!("{wrapper}/{name}"), directory)
                    .is_err(),
                "unexpected wrapper entry {name}"
            );
        }
    }

    #[test]
    fn tar_refuses_parent_paths_link_entries_special_types_and_duplicates() {
        let wrapper = "overexile-v2.0.0-linux-x86_64";
        for (name, kind) in [
            ("../outside".to_string(), tar::EntryType::Regular),
            (format!("{wrapper}/link"), tar::EntryType::Symlink),
            (format!("{wrapper}/pipe"), tar::EntryType::Fifo),
            (format!("{wrapper}/hardlink"), tar::EntryType::Link),
            (format!("{wrapper}/pax"), tar::EntryType::XHeader),
            (format!("{wrapper}/../outside"), tar::EntryType::Regular),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let archive = temp.path().join("unsafe.tar.gz");
            make_tar(&archive, &[(&name, kind, b"data")]);
            assert!(
                extract(
                    &archive,
                    &temp.path().join("extract"),
                    "2.0.0",
                    Platform::LinuxX86_64
                )
                .is_err(),
                "{kind:?}"
            );
            assert!(!temp.path().join("outside").exists());
        }
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("duplicate.tar.gz");
        let name = format!("{wrapper}/file");
        make_tar(
            &archive,
            &[
                (&name, tar::EntryType::Regular, b"old"),
                (&name, tar::EntryType::Regular, b"new"),
            ],
        );
        assert!(extract(
            &archive,
            &temp.path().join("extract"),
            "2.0.0",
            Platform::LinuxX86_64
        )
        .is_err());
    }

    #[test]
    fn zip_rejects_unsafe_paths_case_aliases_and_symlinks() {
        let wrapper = "overexile-v2.0.0-windows-x86_64";
        for name in [
            "../outside".to_string(),
            format!("{wrapper}/../outside"),
            format!("{wrapper}/C:stream"),
            format!("{wrapper}/AUX.txt"),
            format!("{wrapper}/folder\\file"),
            format!("{wrapper}/file."),
            "other-wrapper/file".to_string(),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let archive = temp.path().join("unsafe.zip");
            let mut writer = ZipWriter::new(File::create(&archive).unwrap());
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"test").unwrap();
            writer.finish().unwrap();
            assert!(extract(
                &archive,
                &temp.path().join("extract"),
                "2.0.0",
                Platform::WindowsX86_64
            )
            .is_err());
            assert!(!temp.path().join("outside").exists());
        }
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("aliases.zip");
        let mut writer = ZipWriter::new(File::create(&archive).unwrap());
        for name in ["README", "readme"] {
            writer
                .start_file(format!("{wrapper}/{name}"), SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"test").unwrap();
        }
        writer.finish().unwrap();
        assert!(extract(
            &archive,
            &temp.path().join("extract"),
            "2.0.0",
            Platform::WindowsX86_64
        )
        .is_err());

        let archive = temp.path().join("symlink.zip");
        let mut writer = ZipWriter::new(File::create(&archive).unwrap());
        writer
            .add_symlink(
                format!("{wrapper}/link"),
                "outside",
                SimpleFileOptions::default(),
            )
            .unwrap();
        writer.finish().unwrap();
        assert!(extract(
            &archive,
            &temp.path().join("symlink-extract"),
            "2.0.0",
            Platform::WindowsX86_64
        )
        .is_err());
    }

    #[test]
    fn oversized_tar_entry_is_rejected_without_expanding_it() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("oversized.tar.gz");
        let mut gzip = GzEncoder::new(File::create(&archive).unwrap(), Compression::fast());
        let mut header = tar::Header::new_ustar();
        header
            .set_path("overexile-v2.0.0-linux-x86_64/oversized")
            .unwrap();
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(MAX_FILE + 1);
        header.set_cksum();
        gzip.write_all(header.as_bytes()).unwrap();
        gzip.write_all(&[0u8; 1024]).unwrap();
        gzip.finish().unwrap();
        let destination = temp.path().join("extract");
        assert!(extract(&archive, &destination, "2.0.0", Platform::LinuxX86_64).is_err());
        assert!(!destination
            .join("overexile-v2.0.0-linux-x86_64/oversized")
            .exists());
    }
}
