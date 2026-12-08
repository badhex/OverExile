# OverExile Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use
> superpowers:test-driven-development and execute the tasks in this plan.
> Independent domains can be implemented in parallel.

**Goal:** A real, interactive Solved Exile overlay for the user's running
PoE2 client with automatic guide synchronization and safe native input.

**Architecture:** Rust core and Wry WebView. The real website supplies
the planner controls and calculations. Desktop window capture and public
tree metadata supply registration and comparison. Linux uses layer-shell
and a native input region; Windows/macOS use desktop window adapters.

**Tech Stack:** Rust 1.90, serde, SQLite, Snappy, image, Wry/Tao, GTK,
Wayland layer-shell, X11 window metadata, native capture adapters.

**Spec:** docs/superpowers/specs/2026-12-07-overexile-design.md

## Global Constraints

- No game memory, hooks, injection, input automation or anti-cheat bypass.
- Import only site-specific allowlisted build data; never copy credentials.
- Display the live website, not a replica.
- The primary game-tree view must be click-through outside visible
  interactive regions, with full planner/edit mode available.
- Selection changes update highlighting automatically; do not require
  routine game interaction besides normal gameplay.
- Use public versioned tree data; fail closed on missing evidence.
- Linux tested on this computer; distinguish other platforms' validation.

## Review Focus

- A locked or changing Firefox database: copy a coherent read-only snapshot,
  reject corruption and never modify the browser's database.
- An in-flight selected-build calculation: do not reuse stale node IDs.
- Modal/sidebar resize: recompute input regions and preserve full site access.
- Target disappears, passive window closes or viewport changes: hide stale
  highlights and interactive surface.
- Ambiguous tree registration or allocation evidence: no false comparison.

### Task 1: Build and guide data

**Files:** src/build.rs, tests in module; public metadata cache downloaded
from the official versioned GGG export.

**Interface:** import Firefox profile build storage to a string map.
TreeGraph parsed from GGG JSON; build selection holds name, ID, version,
node IDs and optional weapon-set assignments. Serialize a valid native
guide using graph IDs and write only an owned output file.

- [ ] Write tests for allowlist, compressed values, import snapshot,
  numeric ID mapping, weapon sets, and stale/version mismatch.
- [ ] Run `cargo test --no-default-features --lib build`; see red tests.
- [ ] Implement bounded read-only import and validated guide serialization.
- [ ] Run the build tests and full core suite; see pass.

### Task 2: Visual registration/comparison

**Files:** src/vision.rs, tests in module.

**Interface:** receive image pixels and public graph coordinates,
detect passive screen and return a reliable scale/translation and
visible allocation evidence. Produce per-node marker coordinates.

- [ ] Write synthetic tests for transformed nodes, outliers, ambiguous
  matching, allocation status, and negative passive detection.
- [ ] Run `cargo test --no-default-features --lib vision`; see red tests.
- [ ] Implement visual matching and confidence checks; test against
  the actual captured game frame without committing its artwork.
- [ ] Run the core suite and report reliability on real data.

### Task 3: Website adapter

**Files:** assets/bridge.js, tests/bridge.test.cjs or equivalent tests.

**Interface:** injected origin-scoped adapter measures actual DOM, sends
IPC JSON snapshots (mode, rects, current build) and provides targeted
original overlay control/marker drawing. Preserve the entire website
in planner mode.

- [ ] Write tests for origin gating/DOM layout, transparent center,
  dynamic dialog bounds and build identity.
- [ ] Run JS tests; see red.
- [ ] Implement real-site styles and event-driven bridge; test with live
  site in isolated WebKit view.
- [ ] Run tests; verify expected UI behavior.

### Task 4: Native desktop and capture

**Files:** Cargo.toml, src/main.rs, src/platform/*.rs, src/overlay.rs,
scripts/bootstrap-linux.sh, scripts/run.sh, README.md.

**Interface:** desktop backend locates game, sends geometry and rendered
pixels; common WebView receives IPC snapshots and paints markers.
Visibility state machine shows overlay only for eligible passive screen
and gives pointer/keyboard input to visible web regions.

- [ ] Write Rust tests for input region/visibility, viewport invalidation,
  and safe IPC decoding. Run red.
- [ ] Implement native Linux layer-shell, X11 game capture and WebView host.
- [ ] Implement portable Windows/macOS window/capture targets and native
  cursor passthrough behavior.
- [ ] Run `cargo test`, `cargo build`, live launch, verify actual UI,
  and document concrete limits and platform setup.
