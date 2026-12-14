# Native CI and release workflows

The active workflows are in [`.github/workflows/`](../../.github/workflows/).
This directory contains reference copies. GitHub requires **Workflows: Read
and write** permission to change the active files.

The release workflow builds and tests the native Linux, Windows, Apple Silicon
macOS, and Intel macOS distributions. In the Linux job, **Build Linux x86-64
Flatpak** uses the same tested executable as the tarball. **Install the Flatpak
and verify tray startup** installs that bundle in a disposable user installation
and launches it before upload. Publication requires all four native archives,
the Flatpak bundle, and matching SHA-256 checksums. A failed run keeps an unpublished draft.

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
