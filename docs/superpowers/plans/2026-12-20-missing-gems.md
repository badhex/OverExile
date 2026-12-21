# Missing gems implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tell a PoE2 player what to cut, move or level for the selected guide stage.

**Architecture:** Keep a bounded gem list with the existing character snapshot. Compare it with the verified active guide groups inside the page. Mount a collapsible section in the Skills guide, including beside Gemcutting.

**Tech Stack:** JavaScript, Rust desktop injection, Node, WebKitGTK and the KDE helper.

**Spec:** [Approved design](../specs/2026-12-20-missing-gems-design.md)

## Global constraints

No extra account requests or changes to game files, the native Gemcutting filter or the snapshot sent to the desktop. Preserve PoE1 and the planner’s inspection and scrolling behavior.

## Review focus

- Never reuse a stale comparison across character or skill-set changes.
- Assign each owned gem to at most one guide socket.
- Match renamed supports and keep valid links in place.
- Treat absent levels or unavailable snapshots as unknown.
- Keep controls inside the guide even with little room beside Gemcutting.

### Task 1 — Compare linked gems

- [ ] In `tests/bridge.test.cjs`, exercise `compare` with missing skills, misplaced supports, duplicate links, aliases and levels. Check `assert.equal(result.count, 0)` for a complete set and `assert.equal(result.count, 1)` for one known level deficit. Verify incomplete data separately.
- [ ] Run `node --test tests/bridge.test.cjs` and confirm the new cases fail.
- [ ] Add `assets/missing-gems.js` with bounded group readers and `compare(guide, character)` returning grouped changes, count and coverage. Prefer correct links before assigning a spare gem elsewhere.
- [ ] Connect `assets/character-profile.js` and `assets/character-comparison.js` to retain only the current character’s summary and provide a read-only tracker view. Keep guide identities in `assets/bridge.js` local to the page.
- [ ] Re-run the tests, including stage switches, and commit the passing data comparison.

### Task 2 — Show the tracker

- [ ] Add failing Skills and Gemcutting scenarios to `tests/bridge-webkit.py` checking the summary, expanded rows, unavailable state, change of stage, inspector and PoE1 isolation.
- [ ] Mount `Missing gems` with `assets/bridge.js` and supply the module through `src/desktop.rs`, WebKit and `native/kde-overlay/test_clipboard_focus.py`. Use the current theme and translate controls via `assets/overlay-locales.json`.
- [ ] Document use in `docs/user-guide.md`. Run `node --test tests/*.test.cjs`, `xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py --game-guides-only`, `cargo test --locked` and native helper checks. Check a disposable planner profile, then commit the UI.
- [ ] Review the full change and run 0.7.6 locally after tests pass.
