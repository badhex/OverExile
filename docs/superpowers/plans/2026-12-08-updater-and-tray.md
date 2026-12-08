# Release updater and native tray Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use checkbox syntax for tracking.

**Goal:** Add cross-platform tray management and safe automatic release updates.

**Architecture:** Pure Rust release checking/staging and a separate worker for
bundle replacement. Native tray controls and an update manager share lifecycle
logic in the Qt and Wry controller loops.

**Tech Stack:** Rust 1.90, existing curl/SHA-256, tar/zip, fs2, tray-icon 0.26 KSNI/native.

**Spec:** `docs/superpowers/specs/2026-12-08-updater-and-tray-design.md`.

## Global Constraints

Linux x86-64, Windows x86-64, both Mac architectures; no stored token,
no elevation, no automatic source-tree replacement, no game input, no
profile writes by updater. Keep existing portable archive names.

## Review Focus

- Missing/private releases, older or prerelease versions, wrong platform.
- Digest mismatch, unsafe archive entry, extra files in installed directory.
- A running process holds the old bundle; failed swap/relaunch restores it.
- Source build cannot install; a private repository does not prevent startup.
- Tray pause and update restart revoke native input and do not interrupt auth.
- Both macOS architecture bundles include and sign their updater.

## Tasks

### 1. Release checking, extraction, and updater worker

Files: `src/update.rs` (or `src/update/`), `src/bin/overexile-updater.rs`,
`src/lib.rs` (module declaration), local unit/integration tests.

Interface: `Platform::current() -> Option<Platform>`;
`check_latest(current: &str, platform: Platform) -> Result<ReleaseCheck>` with
`ReleaseCheck::{UpToDate, Unavailable, Available(ReleaseCandidate)}`;
`ReleaseCandidate::version() -> &str`;
`ManagedInstall::detect(exe: &Path, version: &str) -> Result<Option<Self>>`;
`ManagedInstall::try_run_lock(&self) -> std::io::Result<File>`;
`ManagedInstall::stage(&self, candidate: &ReleaseCandidate) -> Result<PreparedUpdate>`;
`PreparedUpdate::version() -> &str`;
`PreparedUpdate::launch(self, args: &[String], data_dir: &Path) -> Result<()>`;
`run_worker(ticket: &Path) -> Result<()>`. ManagedInstall is Clone.
Worker relaunch sets `OVEREXILE_SKIP_AUTO_UPDATE=1` for one startup. It writes
an optional bounded `update-result.json` in app data (`message`, `success`).

- [x] Write and run failing tests for stable exact-version/platform selection.
- [x] Implement fixed public HTTPS release/checksum download.
- [x] Write and run tests for marker detection, archive validation, digest
  mismatch, install lock contention, and safe swap rollback in temp folders.
- [x] Implement bounded archive staging and worker relaunch; use no real install
  or private account in tests.
- [x] Run `cargo test --locked --no-default-features --lib update::`.

### 2. Native tray

Files: `src/desktop/tray.rs` and tray-specific fixtures/tests.

Interface: `TrayAction::{Resume, Pause, CheckUpdates, ToggleAutoUpdate,
InstallUpdate, OpenReleases, Quit}`; `TrayState` with public fields
`paused: bool`, `overlay_status: String`, `update_status: String`, `update_ready: bool`,
`auto_update: bool`, `auto_supported: bool`, `can_check: bool`,
`can_install: bool`; `Tray::new() -> Result<Self>`;
`Tray::refresh(&mut self, state: &TrayState)`;
`Tray::poll(&mut self) -> Option<TrayAction>`.

- [x] Test menu action mapping and state labels/enabled behavior.
- [x] Implement native tray and original small icon, using KSNI on Linux.
- [x] Verify Linux tray registration/menu events in private session if possible.
- [x] Do not change the existing hosts or launch the live game in this task.

### 3. Managed release package

Files: `scripts/package-release.py`, `scripts/test-release.py`,
release workflow template if needed. Infer updater binary beside main
binary; package and validate it for every platform. Add the marker inventory
inside the managed folder/app, with macOS signature files accounted for.

- [x] Add failing packaging tests for inventory, platform-specific worker
  paths, missing updater, and exclusion of user data.
- [x] Implement marker and worker packaging and smoke tests; sign the Mac
  helper before signing and verifying the app bundle.
- [x] Run `python3 scripts/test-release.py`.

### 4. Controller integration

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs`, `src/desktop.rs`,
`src/desktop/qt_backend.rs`, `src/desktop/update_manager.rs`, `src/overlay.rs`.

- [x] Pin Rust 1.90-compatible dependencies and retain default `cargo run`.
- [x] Test pause/resume visibility and safe automatic-update scheduling,
  preference persistence, and filtering one-time relaunch arguments.
- [x] Add version CLI, shared updater state, and tray initialization in both
  hosts. Native tray remains available even when the overlay is hidden.
- [x] Add the verified-update toolbar capability and themed ready button.
  Test the IPC token, visible-context gate, trusted click, and layout cleanup.
- [x] Apply ready updates only at safe times or explicit tray request; close
  owned surfaces and Release locks, then worker relaunches.
- [x] Verify native tray on current Linux session, Windows cross compilation,
  package smoke tests, all Rust/JS and existing native regression suites.
- [x] Document features, limits, and recovery in README, complete review,
  commit source locally, and restart the current development OverExile.

## Verification

- Linux release: 184 Rust tests passed, plus native tray, real tooltip replay,
  native projection and packaged startup tests.
- Bridge: 33 Node tests and 218 WebKit checks passed.
- Windows: cross-compiled application and updater; private Wine tests verify
  fail-closed behavior on unsupported ACLs. Native Windows ACL acceptance
  and macOS runtime tests require their native systems.
- Both macOS architectures are included in the native release workflow
  template. No new GitHub release or public repository change was made.
