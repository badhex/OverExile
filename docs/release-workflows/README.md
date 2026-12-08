# Native CI and release workflows

These two workflow files are inactive templates. GitHub requires repository
**Workflows: Read and write** permission to add them to `.github/workflows/`.
The initial source-publishing credential has Contents write permission, but
GitHub rejected the workflow update. This directory does not execute any jobs.

The release workflow builds and tests the native Linux, Windows, Apple Silicon
macOS, and Intel macOS distributions. It packages the appropriate runtime
files and calculates SHA-256 checksums. It publishes only after all four
archives are present and verified. A failed run keeps an unpublished draft.

## Enable the workflows

A repository maintainer with the required Workflow permission can activate the
templates. From the repository root:

```sh
mkdir -p .github/workflows
cp docs/release-workflows/ci.yml .github/workflows/ci.yml
cp docs/release-workflows/release.yml .github/workflows/release.yml
git add .github/workflows/ci.yml .github/workflows/release.yml
git commit -m 'ci: enable native release builds [release v0.2.0]'
git push origin main
```

Use a GitHub credential with repository Contents and Workflows write
permission. Keep the credential out of source files and remote URLs. The
marker requests the version in Cargo.toml. Alternatively, after activation,
run **Native release** from the Actions tab with the matching version.

The workflow verifies the commit, version, native architecture, tests,
archive contents, and checksums. It can refresh a matching workflow-owned
unpublished draft and replace local fallback archives with native builds.
It does not move existing tags or replace published releases. If the first
release was published with local builds, a maintainer can generate missing
platform archives from that exact tag, or use a new version for a complete
native release.
