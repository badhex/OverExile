use super::Platform;
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const RELEASE_API: &str = "https://api.github.com/repos/badhex/OverExile/releases/latest";
const RELEASE_DOWNLOADS: &str = "https://github.com/badhex/OverExile/releases/download";
const MAX_METADATA: u64 = 2 * 1024 * 1024;
const MAX_CHECKSUMS: u64 = 64 * 1024;
pub(super) const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Version(u64, u64, u64);

impl Version {
    pub(super) fn parse(version: &str) -> Option<Self> {
        let mut parts = version.split('.');
        fn number(part: &str) -> Option<u64> {
            if part.is_empty()
                || (part.len() > 1 && part.starts_with('0'))
                || !part.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            part.parse().ok()
        }
        let version = Self(
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
        );
        parts.next().is_none().then_some(version)
    }
}

#[derive(Debug)]
pub enum ReleaseCheck {
    UpToDate,
    Unavailable,
    Available(ReleaseCandidate),
}

#[derive(Debug)]
pub struct ReleaseCandidate {
    version: String,
    pub(super) platform: Platform,
    archive: Asset,
    checksums: Asset,
}

impl ReleaseCandidate {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub(super) fn download_into(&self, archive: &mut File) -> Result<ArchiveIdentity> {
        let mut checksums = Vec::new();
        self.checksums.download(&mut checksums, 30)?;
        self.checksums.validate(&checksums[..])?;
        let checksum = verified_checksum(&self.archive, &checksums)?;

        self.archive.download(&mut *archive, 300)?;
        archive.sync_all()?;
        Ok(ArchiveIdentity {
            size: self.archive.size,
            sha256: hex(&checksum),
        })
    }
}

#[derive(Clone, Debug, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchiveIdentity {
    pub(super) size: u64,
    pub(super) sha256: String,
}

impl ArchiveIdentity {
    pub(super) fn verify(&self, path: &Path) -> Result<()> {
        ensure!(
            (1..=MAX_ARCHIVE).contains(&self.size),
            "invalid release archive size"
        );
        let expected = parse_digest(&self.sha256)?;
        super::paths::plain_file(path)?;
        let (size, actual) = read_digest(File::open(path)?, self.size)?;
        ensure!(
            size == self.size && actual == expected,
            "release archive checksum or size mismatch"
        );
        Ok(())
    }
}

#[derive(Deserialize)]
struct ReleaseMetadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<AssetMetadata>,
}

#[derive(Deserialize)]
struct AssetMetadata {
    name: String,
    size: u64,
    state: String,
    browser_download_url: String,
    digest: Option<String>,
}

#[derive(Debug)]
struct Asset {
    name: String,
    size: u64,
    url: String,
    digest: Option<[u8; 32]>,
}

impl Asset {
    fn download(&self, destination: impl Write, seconds: u32) -> Result<()> {
        ensure!(
            download_https(&self.url, self.size, seconds, false, destination)?,
            "release asset unavailable ({})",
            self.name
        );
        Ok(())
    }

    fn validate(&self, reader: impl Read) -> Result<()> {
        let (size, digest) = read_digest(reader, self.size)?;
        ensure!(
            size == self.size,
            "release asset size mismatch ({})",
            self.name
        );
        if let Some(expected) = self.digest {
            ensure!(
                digest == expected,
                "GitHub asset digest mismatch ({})",
                self.name
            );
        }
        Ok(())
    }
}

pub(super) fn archive_wrapper(version: &str, platform: Platform) -> String {
    format!("overexile-v{version}-{}", platform.as_str())
}

fn archive_name(version: &str, platform: Platform) -> String {
    let extension = if platform == Platform::LinuxX86_64 {
        "tar.gz"
    } else {
        "zip"
    };
    format!("{}.{extension}", archive_wrapper(version, platform))
}

fn selected_asset(release: &ReleaseMetadata, name: &str, max_size: u64) -> Result<Option<Asset>> {
    let mut assets = release.assets.iter().filter(|asset| asset.name == name);
    let Some(asset) = assets.next() else {
        return Ok(None);
    };
    ensure!(
        assets.next().is_none(),
        "duplicate GitHub release asset {name}"
    );
    let url = format!("{RELEASE_DOWNLOADS}/{}/{name}", release.tag_name);
    ensure!(
        asset.browser_download_url == url,
        "unexpected release asset URL"
    );
    ensure!(asset.state == "uploaded", "incomplete release asset {name}");
    ensure!(
        (1..=max_size).contains(&asset.size),
        "invalid release asset size ({name})"
    );
    let digest = asset
        .digest
        .as_ref()
        .map(|value| {
            let hex = value
                .strip_prefix("sha256:")
                .context("unsupported GitHub asset digest")?;
            parse_digest(hex)
        })
        .transpose()?;
    Ok(Some(Asset {
        name: asset.name.clone(),
        size: asset.size,
        url,
        digest,
    }))
}

pub fn check_latest(current: &str, platform: Platform) -> Result<ReleaseCheck> {
    let mut response = Vec::new();
    if !download_https(RELEASE_API, MAX_METADATA, 30, true, &mut response)? {
        // A private/missing repository, API restriction or unpublished release
        // must never prevent normal application startup.
        return Ok(ReleaseCheck::Unavailable);
    }
    select_release(current, platform, &response)
}

/// The Flatpak channel advances when its signed OSTree repository is deployed.
/// The version file is a discovery hint. Flatpak verifies the actual package.
pub fn check_flatpak_release(current: &str) -> Result<Option<String>> {
    let repo = include_str!("../../packaging/flatpak/repository-url").trim_end();
    let mut response = Vec::new();
    ensure!(
        download_https(&format!("{repo}/version"), 64, 20, false, &mut response)?,
        "Flatpak update repository unavailable"
    );
    let version = std::str::from_utf8(&response)?.trim_end();
    let remote = Version::parse(version).context("invalid Flatpak release version")?;
    let current = Version::parse(current).context("invalid running version")?;
    Ok((remote > current).then(|| version.to_owned()))
}

fn select_release(current: &str, platform: Platform, metadata: &[u8]) -> Result<ReleaseCheck> {
    let current =
        Version::parse(current).context("running version is not a stable release version")?;
    let release: ReleaseMetadata =
        serde_json::from_slice(metadata).context("invalid GitHub release metadata")?;
    if release.draft || release.prerelease {
        return Ok(ReleaseCheck::Unavailable);
    }
    let Some(version) = release.tag_name.strip_prefix('v') else {
        return Ok(ReleaseCheck::Unavailable);
    };
    let Some(latest) = Version::parse(version) else {
        return Ok(ReleaseCheck::Unavailable);
    };
    if latest <= current {
        return Ok(ReleaseCheck::UpToDate);
    }
    let Some(archive) = selected_asset(&release, &archive_name(version, platform), MAX_ARCHIVE)?
    else {
        return Ok(ReleaseCheck::Unavailable);
    };
    let Some(checksums) = selected_asset(&release, "SHA256SUMS", MAX_CHECKSUMS)? else {
        return Ok(ReleaseCheck::Unavailable);
    };
    Ok(ReleaseCheck::Available(ReleaseCandidate {
        version: version.to_owned(),
        platform,
        archive,
        checksums,
    }))
}

fn parse_digest(text: &str) -> Result<[u8; 32]> {
    ensure!(
        text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid SHA-256 digest"
    );
    let mut digest = [0; 32];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)?;
    }
    Ok(digest)
}

pub(super) fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn checksum_for(bytes: &[u8], name: &str) -> Result<[u8; 32]> {
    ensure!(
        bytes.len() as u64 <= MAX_CHECKSUMS,
        "SHA256SUMS is too large"
    );
    let text = std::str::from_utf8(bytes).context("invalid SHA256SUMS text")?;
    let mut selected = None;
    for line in text.lines().filter(|line| !line.is_empty()) {
        let (digest, filename) = line
            .split_once("  ")
            .or_else(|| line.split_once(" *"))
            .context("invalid SHA256SUMS entry")?;
        let digest = parse_digest(digest)?;
        if filename == name {
            ensure!(selected.is_none(), "duplicate archive checksum");
            selected = Some(digest);
        }
    }
    selected.context("release archive is missing from SHA256SUMS")
}

fn verified_checksum(archive: &Asset, checksums: &[u8]) -> Result<[u8; 32]> {
    let checksum = checksum_for(checksums, &archive.name)?;
    if let Some(digest) = archive.digest {
        ensure!(
            digest == checksum,
            "release archive digest differs from SHA256SUMS"
        );
    }
    Ok(checksum)
}

fn read_digest(reader: impl Read, limit: u64) -> Result<(u64, [u8; 32])> {
    let mut reader = reader.take(limit + 1);
    let mut hasher = Sha256::new();
    let size = io::copy(&mut reader, &mut hasher)?;
    ensure!(size <= limit, "release file is larger than expected");
    Ok((size, hasher.finalize().into()))
}

// Use the system curl, not a binary from the extracted package or current
// directory. Never load .curlrc, proxy/certificate overrides, or credentials.
fn public_curl() -> Command {
    #[cfg(target_os = "windows")]
    let mut command = {
        let system_root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mut command = Command::new(Path::new(&system_root).join("System32").join("curl.exe"));
        command.env_clear().env("SystemRoot", &system_root);
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        command
    };
    #[cfg(not(target_os = "windows"))]
    let mut command = {
        let mut command = Command::new("/usr/bin/curl");
        command.env_clear();
        command
    };
    command.args([
        "-q", // Must be the first option: disable user curl configuration.
        "--fail",
        "--silent",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "10",
        "--globoff",
        "--noproxy",
        "*",
        "--user-agent",
        concat!("OverExile/", env!("CARGO_PKG_VERSION")),
    ]);
    command
}

fn download_https(
    url: &str,
    limit: u64,
    seconds: u32,
    metadata: bool,
    mut destination: impl Write,
) -> Result<bool> {
    let mut command = public_curl();
    if metadata {
        command.args(["--header", "Accept: application/vnd.github+json"]);
    }
    let mut curl = command
        .arg("--max-time")
        .arg(seconds.to_string())
        .arg("--max-filesize")
        .arg(limit.to_string())
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot run system curl for public release download")?;
    let mut stdout = curl.stdout.take().expect("piped curl stdout");
    // Also enforce the size ourselves: older curl versions only enforce
    // --max-filesize for responses with a known Content-Length.
    let result = (|| -> Result<()> {
        io::copy(&mut (&mut stdout).take(limit), &mut destination)?;
        let mut extra = [0];
        ensure!(
            stdout.read(&mut extra)? == 0,
            "release download exceeded its size limit"
        );
        Ok(())
    })();
    drop(stdout);
    if let Err(error) = result {
        // Only terminate the curl child we just created, never an app/game.
        let _ = curl.kill();
        let _ = curl.wait();
        return Err(error);
    }
    let status = curl.wait()?;
    if status.success() {
        Ok(true)
    } else if status.code() == Some(22) {
        // curl --fail: public HTTP endpoint unavailable.
        Ok(false)
    } else {
        bail!("public release download failed ({status})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn asset(version: &str, filename: &str, bytes: u64) -> Value {
        json!({
            "name": filename,
            "browser_download_url": format!("https://github.com/badhex/OverExile/releases/download/{version}/{filename}"),
            "size": bytes,
            "state": "uploaded",
            "digest": null
        })
    }

    fn metadata(tag: &str) -> Value {
        json!({
            "tag_name": tag,
            "draft": false,
            "prerelease": false,
            "assets": [
                asset(tag, &format!("overexile-{tag}-linux-x86_64.tar.gz"), 12345),
                asset(tag, &format!("overexile-{tag}-windows-x86_64.zip"), 23456),
                asset(tag, &format!("overexile-{tag}-macos-arm64.zip"), 34567),
                asset(tag, &format!("overexile-{tag}-macos-x86_64.zip"), 45678),
                asset(tag, "SHA256SUMS", 512)
            ]
        })
    }

    fn select(current: &str, platform: Platform, response: &Value) -> Result<ReleaseCheck> {
        select_release(current, platform, &serde_json::to_vec(response).unwrap())
    }

    #[test]
    fn stable_release_has_exact_assets_for_each_platform() {
        for platform in [
            Platform::LinuxX86_64,
            Platform::WindowsX86_64,
            Platform::MacosArm64,
            Platform::MacosX86_64,
        ] {
            let ReleaseCheck::Available(candidate) =
                select("1.2.9", platform, &metadata("v1.2.10")).unwrap()
            else {
                panic!("latest stable release should support {platform:?}");
            };
            assert_eq!(candidate.version(), "1.2.10");
        }
    }

    #[test]
    fn equal_or_older_stable_release_is_up_to_date() {
        for tag in ["v1.2.9", "v1.2.8", "v1.1.99"] {
            assert!(matches!(
                select("1.2.9", Platform::LinuxX86_64, &metadata(tag)).unwrap(),
                ReleaseCheck::UpToDate
            ));
        }
    }

    #[test]
    fn draft_prerelease_and_noncanonical_tags_are_not_installable() {
        for tag in [
            "1.2.10",
            "v1.02.10",
            "v1.2.10-rc.1",
            "v1.2.10+build",
            "v1.2",
        ] {
            assert!(matches!(
                select("1.2.9", Platform::LinuxX86_64, &metadata(tag)).unwrap(),
                ReleaseCheck::Unavailable
            ));
        }
        for field in ["draft", "prerelease"] {
            let mut release = metadata("v1.2.10");
            release[field] = json!(true);
            assert!(matches!(
                select("1.2.9", Platform::LinuxX86_64, &release).unwrap(),
                ReleaseCheck::Unavailable
            ));
        }
    }

    #[test]
    fn requires_exact_platform_filename_and_checksum_asset() {
        let mut release = metadata("v1.2.10");
        release["assets"][0]["name"] = json!("overexile-v1.2.10-linux-arm64.tar.gz");
        assert!(matches!(
            select("1.2.9", Platform::LinuxX86_64, &release).unwrap(),
            ReleaseCheck::Unavailable
        ));
        let mut release = metadata("v1.2.10");
        release["assets"].as_array_mut().unwrap().pop();
        assert!(matches!(
            select("1.2.9", Platform::LinuxX86_64, &release).unwrap(),
            ReleaseCheck::Unavailable
        ));
    }

    #[test]
    fn rejects_ambiguous_or_foreign_asset_metadata() {
        let mut release = metadata("v1.2.10");
        let selected = release["assets"][0].clone();
        release["assets"].as_array_mut().unwrap().push(selected);
        assert!(select("1.2.9", Platform::LinuxX86_64, &release).is_err());

        for (field, value) in [
            (
                "browser_download_url",
                json!("https://example.com/untrusted.tar.gz"),
            ),
            ("digest", json!("sha256:not-a-digest")),
            ("size", json!(0)),
            ("size", json!(u64::MAX)),
        ] {
            let mut release = metadata("v1.2.10");
            release["assets"][0][field] = value;
            assert!(
                select("1.2.9", Platform::LinuxX86_64, &release).is_err(),
                "{field}"
            );
        }
    }

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn exact_checksum_and_github_digest_are_both_required_if_supplied() {
        let mut response = metadata("v1.2.10");
        response["assets"][0]["size"] = json!(3);
        response["assets"][0]["digest"] = json!(format!("sha256:{ABC}"));
        let ReleaseCheck::Available(candidate) =
            select("1.2.9", Platform::LinuxX86_64, &response).unwrap()
        else {
            panic!("matching release unavailable")
        };
        let name = "overexile-v1.2.10-linux-x86_64.tar.gz";
        let checksums = format!("{ABC}  {name}\n");
        assert_eq!(
            hex(&verified_checksum(&candidate.archive, checksums.as_bytes()).unwrap()),
            ABC
        );
        assert!(verified_checksum(
            &candidate.archive,
            format!("{ABC}  wrong.tar.gz\n").as_bytes()
        )
        .is_err());
        assert!(verified_checksum(&candidate.archive, checksums.repeat(2).as_bytes()).is_err());
        assert!(verified_checksum(
            &candidate.archive,
            format!("{}  {name}\n", "0".repeat(64)).as_bytes()
        )
        .is_err());
        assert!(candidate.archive.validate(&b"abc"[..]).is_ok());
        assert!(candidate.archive.validate(&b"bad"[..]).is_err());
        assert!(candidate.archive.validate(&b"abcd"[..]).is_err());
    }

    #[test]
    fn archive_on_disk_must_match_size_and_sha256() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("archive");
        std::fs::write(&archive, b"abc").unwrap();
        let identity = ArchiveIdentity {
            size: 3,
            sha256: ABC.into(),
        };
        assert!(identity.verify(&archive).is_ok());
        for contents in [&b"ab"[..], &b"bad"[..], &b"abcd"[..]] {
            std::fs::write(&archive, contents).unwrap();
            assert!(identity.verify(&archive).is_err());
        }
    }
}
