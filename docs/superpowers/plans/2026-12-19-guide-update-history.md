# Guide changes and Undo Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show optional author changes and undo the most recent successful guide update on the same build.

**Architecture:** Rust summarizes normalized publisher data alongside the existing revision. The browser bridge compares summaries, stages a private saved code in IndexedDB, and reuses Solved Exile's guarded import and Save controls.

**Tech Stack:** Rust, xmltree, serde_json, JavaScript, IndexedDB, Node test, WebKitGTK and KDE WebEngine.

**Spec:** [Guide changes and Undo](../specs/2026-12-19-guide-update-history-design.md)

## Global Constraints

- Keep **Update guide** beside **+ New**. No added prompt or destination picker.
- Preserve the saved name, ID, tracking URL and full or variant selection for both games. Keep the check interval and revision algorithm.
- Keep personal build codes in the browser profile. No additional publisher call for Undo or polling.
- Commit by path or selected hunks so existing local edits stay separate.

## Review Focus

- **Save, then load** must retain the player's newly saved edits.
- A tab with a stale saved build must never overwrite a newer library record.
- Renumbered items and ambiguous stage labels must never create false equipment swaps.
- A storage failure must preserve the last confirmed backup.
- A newer source arriving after preview must produce a summary of the applied version.

---

### Task 1 — Summarize the tracked export

**Files:** `src/build/guides.rs`, new `src/build/guides/summary.rs`, `src/desktop/guide_import.rs` and their unit tests.

**Interfaces:** `Variant::revision_summary(&self, game: Game, title: &str) -> Result<(String, Value)>` and `Variant::export_with_summary(&self, game: Game, title: &str, url: &str) -> Result<(String, String, Value)>`. Emit `summary` with `version: 1`, stages, notes digest and guide title. Each stage has a name, nodes, groups and slot fingerprints.

- [ ] Test `summary_follows_author_content` using `tests/fixtures/full-guide.xml`. Assert `assert_eq!(a["stages"], renumbered["stages"])` and `assert_ne!(a["notes"], edited["notes"])`. In the desktop test assert `assert_eq!(apply["summary"],checked["summary"])` and `assert!(checked.get("code").is_none())`.
- [ ] Run `cargo test --lib summary_follows_author_content` and confirm the missing API.
- [ ] Build bounded summaries from the same normalized XML used to hash the revision. Resolve slot references, hash Notes and item text, keep level and support changes. Attribute only unique stage matches. Preserve legacy export APIs.
- [ ] Run `cargo test --lib build::guides` and `cargo test --bin overexile guide_import`. Expect both suites to pass.
- [ ] Commit the Rust paths with `git commit -m "Describe publisher changes in guide responses"` after staging those paths.

### Task 2 — Compare versions and protect saved codes

**Files:** new `assets/guide-history.js`, new `tests/guide-history.test.cjs`, `src/desktop.rs`, `tests/bridge-webkit.py`, `native/kde-overlay/test_clipboard_focus.py`.

**Interfaces:** `guideChanges(before, after)` returns localized message descriptors or null for a missing baseline. `createGuideHistory(win)` exposes `read(key)` and `change(key, transform)` for atomic per-build state. `guideSavedCode(win, ctx, model)` verifies a device or cloud code against the active source and saved model.

- [ ] Test `assert.equal(guideChanges(null, after), null)`, named skill and gear changes and ambiguous stages. Test `assert.equal(await guideSavedCode(win, stale, model), null)` for mismatched local records and missing cloud codes. Simulate a failed write and assert the last backup is unchanged.
- [ ] Run `node --test tests/guide-history.test.cjs` and expect a missing module.
- [ ] Implement comparisons and profile storage, checking identity and size before staging. Keep pending and confirmed data separate. Load the new module before guide tracking in all three bridge consumers.
- [ ] Repeat the Node command and expect no failures.
- [ ] Commit the module, tests and inclusion hunks with `git commit -m "Compare guide summaries and store protected local snapshots"`.

### Task 3 — Preview, replace and undo

**Files:** `assets/guide-tracking.js`, `assets/bridge.js`, `assets/overlay-locales.json`, `tests/guide-history.test.cjs`, `native/kde-overlay/test_guide_updates.py`, `docs/user-guide.md`, `docs/development.md`.

**Interfaces:** Consume task 1 summaries and task 2 storage. Extend `createGuideChecks` with a revision-guarded restore. Route Update and Undo through the same import controls, document checks and save confirmation. Provide `[data-overexile-guide-preview]` and `[data-overexile-guide-undo]` buttons.

- [ ] Test `assert.equal(checks.read(key).applied, previous)` and `assert.equal(checks.read(key).latest, newest)` after restore. Add live fixture checks for preview, changed response, the last saved loadout after Save then load, reload, Undo, no extra request, same ID and no picker.
- [ ] Run the Node history tests and `bash native/kde-overlay/test_clipboard_focus.sh --guide-updates`. Expect missing restore and preview controls.
- [ ] Capture the matching baseline at import or check. Offer preview in settings. Bind a staged backup to the source before import, refresh after Save then load and promote on confirmed save. Verify the post-save identity and clean state on Undo. Reconcile interrupted changes and invalidate history on relink.
- [ ] Localize the new controls and messages, document the history lifetime, and run `node --test tests/*.test.cjs`, `cargo test --locked`, `xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py` and the KDE test. Expect all targeted checks to pass.
- [ ] Commit feature hunks with `git commit -m "Show guide changes and undo the last in-place update"`. Rebuild the local 0.7.3 release, relaunch it and verify the tray and executable.
