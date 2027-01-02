# OverExile development guide

[Back to README](../README.md) · [User guide](user-guide.md)

## Build from source

Run the commands in this guide from the root of a source checkout. Use Rust 1.90 or newer.

### Linux (Ubuntu/KDE)

Install a C/C++ compiler, CMake, pkg-config, and curl. The Rust WebView backend uses GTK3 and WebKitGTK 4.1. On Ubuntu, the scripts can obtain development dependencies inside the project without sudo or system-wide changes:

```bash
./scripts/bootstrap-linux.sh
./scripts/build-kde-overlay.sh --bootstrap-local
./scripts/run.sh
```

For other distributions, install the equivalent development packages through the official package manager. The KDE host requires Qt 6.8 or newer with Quick, QML, WebEngineQuick, WebChannel, LayerShellQt, and KDE GlobalAccel (Ubuntu: `libkf6globalaccel-dev`). Install the QtQuick, QtWebEngine, and QtWebChannel QML runtime modules. On Ubuntu, their packages are `qml6-module-qtquick`, `qml6-module-qtwebengine`, and `qml6-module-qtwebchannel`. Install `qml6-module-qtquick-controls`, `qml6-module-qtquick-dialogs`, and `qml6-module-qtquick-templates` for native file dialogs.

The startup script selects the KDE host on KDE Wayland. Use `--backend qt` or `--backend gtk` to select a backend explicitly. See the [command-line options](user-guide.md#command-line-options) for other startup settings.

### Windows and macOS

Windows requires Microsoft C++ build tools and the official WebView2 Evergreen Runtime. macOS requires Xcode command-line tools and normal screen-recording permission for the app.

```sh
cargo build --release
cargo run --release
```

These adapters are experimental. Test live behavior on the native operating system before claiming compatibility. The portable adapter uses native window enumeration and capture via XCap, with pointer-region polling for click-through input.

## Architecture

OverExile is a Rust desktop companion. Its WebView hosts the actual Solved Exile website in an isolated profile. The native layer uses Wry/Tao, with WebView2 on Windows and WKWebView on macOS. KDE Wayland uses a separate LayerShellQt/WebEngine host.

1. **Capture:** observe rendered game pixels through desktop APIs. OverExile does not read game memory, hook the game renderer, or send automated input to the game. Linux can sample the visible window with XRender before MIT-SHM transfers the pixels.
2. **Registration:** match visible passives to the pinned public graph for the current planner calculation. A revision change clears the previous camera and allocation evidence before the next projection. Sparse tracking follows frame-to-frame motion. Background registration verifies the geometry and discards uncertain transforms. A separate worker reads allocation evidence so camera tracking does not wait for comparison scans.
3. **Comparison:** use node frames, icon brightness, and thin connection-line evidence to confirm allocations. Independent jewel allocations do not require a connecting path. Clip geometry to the visible tree and exclude native tooltips. Retain recent verified evidence through short occlusions, but do not renew it from uncertain observations.
4. **Planner bridge:** observe the selected build, calculated nodes, and panel bounds. Reject stale calculation state when the selection changes. Limit mouse input to the measured panel regions in Actual allocation; Planning exposes the full interactive planner. The bridge does not access sign-in credentials.
5. **Rendering:** project registered comparison paths, site pixels, and the real Node power effect over the game. The KDE host separates measured website regions from its native drawing window. Replace each transparent frame and discard superseded camera frames. The renderer retains full-resolution effect pixels and clears regions from the previous frame.
6. **Native guide.** Synchronize the selected PoE2 build and stage to `OverExile.build` in the game’s watched BuildPlanner directory. Resolve the current skill groups and their linked supports through Solved Exile’s versioned display catalogue to the native gem IDs used by Gemcutting. The allocated-passive filter requires two separate game captures to reverse a known allocation or connection. Replaying a cached frame cannot confirm a change. The writer compares the parsed guide with the existing managed file before creating a replacement. After a successful export the game handles planned passives, and OverExile draws off-build allocations, search results, and Node power. An unavailable or disabled export uses the overlay for planned passives.

While the window monitor waits for the game, it checks the sibling `poe2_production_Config.ini` for a completed save. The `[UI] active_builds` value is a JSON array of character names and game-visible guide paths. OverExile targets the single saved entry or the named `--guide-character`. It verifies its guide and the original config contents before replacing the settings file.

The first-run passive graph downloads in the background while the hidden browser loads. The graph must match its pinned SHA-256 digest. The browser loads the live Solved Exile site. For native panel detection, each release includes compact measurements of the lettering on the game’s title plaques. The generator uses the game fonts to update those measurements when a heading changes.

## Tests

Run the core, desktop, and browser-companion tests:

```bash
source scripts/env.sh # Linux local dev dependencies, if used
cargo test
cargo test --no-default-features --lib
node --test tests/bridge.test.cjs tests/browser-import.test.cjs tests/guide-history.test.cjs tests/guidance.test.cjs tests/passive-scoring.test.cjs
python3 scripts/test-release.py
```

The offline tests check Solved Exile worker requests, rejected and incomplete results, and the order of independent upgrades. After a Solved Exile update, also run the live tests with Node.js, Playwright and Chromium. These use synthetic data in fresh signed-out browsers to check calculations, every available theme, guide imports in all three layouts and smaller windows in both games. Set `OVEREXILE_CHROMIUM` to use an existing Chromium executable.

```bash
node --test tests/solved-exile.live.cjs tests/solved-exile-ui.live.cjs
```

The live check exercises the current planner exports, PoE2 calculations and PoE1 passive preview. A missing function or an unexpected response fails the check. Signed-in account and cloud readers are checked for availability only. Their data and error handling are covered with fixtures.

The guide history tests cover publisher summaries, saved build identity and recovery after an interrupted write. The native `--guide-updates` test also uses a disposable Solved Exile profile to exercise preview, update, Undo, reload and relinking. The publisher replies are fixtures. No signed-in account is required.

For the Linux native helper:

```bash
./scripts/build-kde-overlay.sh
ctest --test-dir target/kde-overlay --output-on-failure
python3 native/kde-overlay/test_protocol.py
# Check sampled XRender capture against exact pixel decimation (Linux).
xvfb-run -a cargo test --release --bin overexile scaled_shm_matches_exact_decimation -- --ignored
# Check Ctrl+K consumption/release with a dummy window on isolated X11.
OVEREXILE_TEST_HOTKEY_XVFB=1 xvfb-run -a cargo test --release --bin overexile x11_shortcut_consumes_only_while_registered -- --ignored
```

For Linux browser interaction and compositor tests:

```bash
GDK_BACKEND=x11 xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py
GDK_BACKEND=x11 xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py --locale-only
scripts/test-gtk-stacking.sh
native/kde-overlay/test_virtual_wayland.sh
native/kde-overlay/test_browser_alpha.sh
native/kde-overlay/test_browser_alpha.sh --pixel-quality 1.25
native/kde-overlay/test_browser_alpha.sh --real-site
native/kde-overlay/test_fullscreen_focus.sh
OVEREXILE_TEST_FOCUS_STALL=1 native/kde-overlay/test_fullscreen_focus.sh
native/kde-overlay/test_clipboard_focus.sh
native/kde-overlay/test_clipboard_focus.sh --planner-windows
native/kde-overlay/test_clipboard_focus.sh --mobalytics-guide
native/kde-overlay/test_clipboard_focus.sh --full-guide-import
native/kde-overlay/test_clipboard_focus.sh --guide-updates
native/kde-overlay/test_clipboard_focus.sh --game-panel-guides
native/kde-overlay/test_clipboard_focus.sh --authentication-return
```

The virtual-compositor tests require KWin, Spectacle, Xvfb, and the Qt runtime. They use disposable profiles, not the user's live build. The real-site test requires network access. Pixel-quality tests accept scale factors `1`, `1.25`, and `2`.

To test panel opacity in WebKit, run `GDK_BACKEND=x11 xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py --panel-opacity-only`. It samples both side panels over a colored background and checks that the passive tree stays opaque after switching to Planner at 80% global opacity. The KDE `--real-site` test measures the left panel at 0%, 50%, and 100% in Config and Game tree, then checks the Planner tree at 90% global opacity.

The fullscreen focus tests start a separate KWin/XWayland session with synthetic game and desktop panel windows. They check that the Items guide and its button stay visible during a brief delay and recover if KWin removes the stacking script. They also verify that the planner and highlights return after a game restart or a longer pause with the tree open. The stall test checks that recovery leaves keyboard focus in the other application until a new user action.

The clipboard focus test requires `wl-copy` and `wl-paste` from `wl-clipboard`. It uses private Xvfb and KWin with disposable text fixtures.

`scripts/test-gtk-stacking.sh` runs the release GTK controller under both KWin/X11 and KWin/XWayland. It requires Python Tk, Pillow, Python Xlib, Xvfb and `xprop`. The `--authentication-return` browser test uses OpenSSL and local HTTPS pages to check cancelling sign-in and choosing whether to leave an unsaved planner.

The `--planner-windows` test opens the live planner in a disposable profile. It checks native file import, planner tabs, dialogs, and the return to Actual allocation. The test does not sign in or save to the user's build library.

Use `cargo run --release -- --capture /tmp/poe2.png` for an explicit development capture of the game window. Do not commit private screenshots or local build data.

## Release maintenance

Keep the version in `Cargo.toml` and `Cargo.lock` in sync. Follow the repository's branch protection rules when you change the [release workflows](../.github/workflows/).

An approved main-branch commit with a release marker such as `[release v0.2.1]` starts the native release workflow. A maintainer can also run **Native release** from GitHub Actions for the matching version. Ordinary commits and pull requests run the separate CI checks.

The workflow builds and tests native Linux, Windows, Apple Silicon macOS, and Intel macOS archives. The Linux job also builds an x86-64 Flatpak from the tested executable, installs the bundle in a disposable user installation, and verifies its tray startup before uploading it alongside the tarball. Publication requires all five downloads and their entries in `SHA256SUMS`. Failed builds leave the draft unpublished for retry.

Use `scripts/package-release.py package` to create a local test archive. Supply the built Rust executable, updater, and required native helper or loader. The packager checks the binary format, architecture, and version. It includes only named binaries and public documents. The smoke test runs `--help` without accessing game or browser data. The Windows archive includes the official WebView2 loader redistribution license and notices.

On Linux, `package` creates both distributions. Pass `--archive-only` to create just the tarball. To build only the Flatpak, install Flatpak, `desktop-file-validate`, AppStream with its Compose add-on, and the GNOME 51 runtime from Flathub. The release uses the GTK backend and the sandbox-aware StatusNotifierItem tray. The following example uses the 0.5.9 source tree.

```sh
flatpak install --system flathub org.gnome.Platform//51
cargo build --release --locked --bin overexile
python3 scripts/package-release.py flatpak --version v0.5.9 --binary target/release/overexile --output dist
bash scripts/test-tray-controller.sh --flatpak dist/overexile-v0.5.9-linux-x86_64.flatpak
```

This command creates a local development bundle. The release workflow signs the final bundle, adds its update origin, and publishes the repository. The packager checks the executable inside the runtime and exports the application menu entry, icon, and AppStream metadata. The tray test installs the bundle in a disposable user installation, captures a synthetic game window, checks access to game settings, and exercises the tray on a private X server and D-Bus session. That test uses Python Xlib and a system-wide copy of the runtime.

## Source layout

| Path | Purpose |
| --- | --- |
| `src/build.rs`, `src/build/browser_bundle.rs` | Browser imports, passive data, native guide, and export-file validation. |
| `browser-import/` | User-triggered, origin-limited WebExtension exporter. |
| `src/vision.rs`, `src/vision/power.rs` | Tree recognition, registration, allocation evidence, and Node power geometry. |
| `src/vision/panels.rs`, `src/desktop/game_screen.rs` | Inventory and Skills recognition, guide placement, and ordering of open game screens. |
| `src/overlay.rs` | IPC validation, input regions, and visibility rules. |
| `assets/bridge.js` | Solved Exile overlay adapter. |
| `assets/overlay-locales.json` | Translations shared by the browser overlay and native UI. Keys are the English messages. Each translation preserves the message’s named placeholders. |
| `assets/game-headers/` | Localized game panel titles and recognition data. The Rust vision tests cover scaled headings and game captures. |
| `src/platform/` | Desktop capture and native input/focus integration. |
| `src/desktop.rs`, `src/desktop/` | Application controller, planning, camera alignment, motion cache, tray, and updates. |
| `native/kde-overlay/` | KDE LayerShellQt/WebEngine presentation host. |

References: [GGG build planner format](https://www.pathofexile.com/developer/docs/game#buildplanner), [official PoE1 passive data](https://github.com/grindinggear/skilltree-export) and [official PoE2 passive data](https://github.com/grindinggear/poe2-skilltree-export).
