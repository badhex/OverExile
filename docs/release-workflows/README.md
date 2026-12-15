# Native CI and release workflows

The active workflows are in [`.github/workflows/`](../../.github/workflows/).
This directory contains reference copies. GitHub requires **Workflows: Read
and write** permission to change the active files.

The release workflow builds and tests the native Linux, Windows, Apple Silicon
macOS, and Intel macOS distributions. In the Linux job, **Build Linux x86-64
Flatpak** uses the same tested executable as the tarball. **Install the Flatpak
and verify tray startup** installs that bundle in a disposable user installation
and launches it before upload. Publication requires all four native archives,
the Flatpak bundle, and matching SHA-256 checksums. The Linux job also upgrades a disposable installation through the real Flatpak portal with a temporary signing key.

Linux checks cache compiled Rust dependencies and Ubuntu packages. APT selects the package versions from the signed Ubuntu indices. Downloads run in parallel, verify SHA-512 or SHA-256, and retry a slow Ubuntu mirror against a second official mirror. GitHub saves verified packages before compilation so a later test failure can reuse them on retry. The release job caches the GNOME runtime by its Flathub commit and verifies its signature on restore. Preparing that runtime runs alongside the native Rust build.

The publish job signs the tested Flatpak commit and repository metadata, embeds the update origin and public key in the release bundle, then checksums the final assets. Once GitHub publishes the release, the **flatpak-updates** job deploys the signed repository to GitHub Pages. If that deployment fails, rerun the failed job while the release is still the latest.

If the release is already public and **flatpak-updates** was skipped, run **Recover Flatpak updates** from `main`. Use the run ID from **Native build run** at the bottom of the release notes. From 0.6.1 onward, expand **Build details** to find it. Recovery deploys the signed Pages artifact from that run while GitHub still retains it. [Recovery workflow](../../.github/workflows/recover-flatpak.yml)

Enable GitHub Pages with **GitHub Actions** as the source. The `flatpak-signing` Actions environment accepts deployments from `main` and holds the armored OpenPGP private key in `FLATPAK_SIGNING_KEY` and its public fingerprint in `FLATPAK_SIGNING_FINGERPRINT`. Keep an offline backup of the signing key. Existing installations trust its public key.

## Publish a release

1. Set the same new version in `Cargo.toml` and `Cargo.lock`. Add the player-facing notes in `docs/releases/vMAJOR.MINOR.PATCH.md` for inclusion on the published release.
2. Approve and merge the release source pull request into `main`.
3. Run **Native release** from the Actions tab with the approved version.

Alternatively, include one release marker (for example `[release v0.4.5]`) in
the approved merge commit message. The release workflow checks that the
marker matches `Cargo.toml`. Ordinary pull requests and main-branch pushes
run CI without publishing a release.

Keep credentials out of source files and remote URLs. Do not bypass branch
protection to publish a release.

The workflow verifies the commit, version, native architecture, tests,
archive contents, and checksums. It can refresh a matching workflow-owned
unpublished draft and replace local fallback archives with native builds.
It does not move existing tags or replace published releases. If the first
release was published with local builds, a maintainer can generate missing
platform archives from that exact tag, or use a new version for a complete
native release.
