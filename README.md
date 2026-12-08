<h1 align="center">
  <img src="assets/overexile-banner.svg" alt="OverExile — Live build guidance for Path of Exile 2" width="1000">
</h1>

<p align="center">
  <a href="https://buymeacoffee.com/yw8bg7mau">
    <img src="assets/buy-me-a-coffee.png" alt="Buy me a coffee" width="200">
  </a>
</p>

OverExile is a Rust desktop companion for Path of Exile 2. It opens the
actual [Solved Exile planner](https://app.solvedexile.com/poe2) in an
isolated browser view. The live website supplies the build selector,
calculations, history, inspector, notes, items, skills, and configuration.

In Actual allocation mode, the center stays transparent and click-through.
PoE2 draws the tree and receives mouse input. OverExile matches visible
nodes to the public passive graph. It draws allocation differences and
the site's Node power highlights without accessing game memory.

## OverExile in action

![Live PoE2 passive tree with OverExile's build paths, calculations, and DPS Node power highlights](assets/overexile-live-node-power.png)

*Actual allocation mode: cyan paths guide the build on the live game tree.
Solved Exile's DPS Node power markers and percentages show the potential gains.*

## Release downloads

For a prebuilt installation, use the repository's [Releases page](../../releases).
The native release pipeline produces these archives when all platform builds
and tests succeed. The [workflow templates](docs/release-workflows/) describe
how a repository maintainer can enable the pipeline:

| Archive | Target | Start the app |
| --- | --- | --- |
| `overexile-v0.2.0-linux-x86_64.tar.gz` | Ubuntu x86-64 Linux (see `RUNTIME.md` for the supported baseline) | Extract and run `./overexile`. Keep `overexile-kde-host` beside it. |
| `overexile-v0.2.0-windows-x86_64.zip` | x86-64 Windows | Extract and run `overexile.exe`. Keep `WebView2Loader.dll` beside it. |
| `overexile-v0.2.0-macos-arm64.zip` | Apple Silicon, macOS 15+ | Extract and open `OverExile.app`. |
| `overexile-v0.2.0-macos-x86_64.zip` | Intel, macOS 15+ | Extract and open `OverExile.app`. |

Check the assets actually listed on the release, verify them against
`SHA256SUMS`, and read the included `RUNTIME.md` for installation details.
The archive build script includes this README, its illustrations, the MIT
license, and the `browser-import` companion. The archives do not include
user profiles, private build libraries, extracted game assets, or game executables.
No Rust compiler is needed to run a prebuilt archive. Local Linux builds
can target Ubuntu 26.10, rather than the native pipeline's Ubuntu 26.04
baseline. Windows archives can contain a cross-build. See `RUNTIME.md`
and the release notes for the available platforms and verified build status.

Linux requires the system GTK/WebKitGTK and Qt/KDE runtime packages listed
in `RUNTIME.md`. Windows requires the official Microsoft WebView2 Evergreen
Runtime. macOS uses the system WKWebView and requires Screen & System Audio
Recording permission. The native workflow's macOS bundles are ad hoc signed, not notarized;
use the normal OS security approval process only for a trusted download.
Windows and macOS native builds and automated tests do not establish live
game compatibility; both runtime adapters remain experimental.

## Tray controls and automatic updates

Version 0.2.0 is the first release with the managed auto-updater and tray controls.

OverExile has a native system tray icon on Linux and Windows. On macOS,
the icon is in the menu bar. The icon remains available when the game or
passive tree is closed. Open its menu for these controls:

- **Show / resume:** restore a collapsed or paused overlay. The normal
  passive-tree visibility checks still apply.
- **Pause overlay:** hide the site panels and highlights for this run.
  Closing and reopening the tree does not cancel the pause. An update
  restart preserves the pause so only Show / resume restores the overlay.
- **Check for updates:** check the public GitHub release for your platform.
- **Automatic updates:** enable or disable automatic checks and restarts.
  OverExile saves this preference in its application data directory.
- **Install update and restart:** apply a verified, downloaded release now.
  This control is unavailable during sign-in.
- **Open release page:** open the OverExile GitHub Releases page.
- **Quit OverExile:** close the companion without closing the game.

Linux uses the StatusNotifierItem desktop tray protocol. KDE Plasma includes
this tray. Other desktops need a compatible tray host. If a tray is not
available, the existing overlay controls still work.

### How automatic updates work

New release archives include the updater executable and a release inventory.
Extract the complete archive into its own writable folder. On macOS, keep
the complete `OverExile.app` bundle intact in a writable Applications folder.
Do not put personal files inside these managed installations.
On Windows, automatic installation requires a filesystem that preserves
Windows access-control lists (DACLs). Wine does not preserve the required
private workspace protection, so use manual release downloads and installs
when running OverExile under Wine.

For managed installations, automatic updates are on by default. OverExile
checks at startup and every six hours in the background. It accepts only a
newer stable release for the current platform. It verifies the archive
against the release's `SHA256SUMS` and GitHub's asset digest when available.

The updater waits until the game overlay is idle before an automatic
restart. It does not restart during passive-tree editing, sign-in, or
while Solved Exile indicates unsaved changes.
When a release is ready, the planner toolbar shows an **OverExile update
ready · restart** button. The tray icon also shows the ready state and a
restart action. These controls install the same verified release.
Save your current planner changes before requesting a manual restart.
The standalone planner requires an explicit **Install update and restart**.
The update worker replaces the complete release, including its native
helper or dependent libraries, after the running app exits. It waits for
the new native controller to confirm startup. If the replacement fails
to start, the worker restores and restarts the previous release. If startup
cannot be confirmed while the new process is still running, the worker
keeps both releases and reports the unconfirmed result instead of
interrupting that process. Saved builds and browser profiles remain
outside the release folder.

Development builds and incomplete or modified release folders do not update
themselves. Use **Open release page** to download an archive manually.
The first published archives without an updater require a manual upgrade
to an updater-enabled release. An unavailable or private GitHub repository
does not prevent OverExile from starting. Public release checks do not use
a GitHub access token.

These checks verify integrity against the published GitHub release. They
do not replace publisher signing or macOS notarization. The updater never
requests administrator access or disables operating-system security checks.

## Start on Ubuntu/KDE

Use a normal borderless or windowed game on X11 or KDE Wayland. Proton's
XWayland fullscreen window is supported by the KDE layer-shell host.

Install Rust 1.90 or newer, a C/C++ compiler, CMake, pkg-config, and curl.
The Linux Rust WebView build uses GTK3, WebKitGTK 4.1, and gtk-layer-shell.
On an Ubuntu installation without the development packages, obtain them
in the project (no sudo or system-wide changes):

```bash
./scripts/bootstrap-linux.sh
./scripts/build-kde-overlay.sh --bootstrap-local
./scripts/run.sh
```

On other Linux distributions, install the equivalent development
packages using the distribution's official package manager. The KDE
host requires Qt 6.8 or newer with Quick, QML, WebEngineQuick, WebChannel,
LayerShellQt, and KDE GlobalAccel (Ubuntu: `libkf6globalaccel-dev`).
It also requires the QtQuick, QtWebEngine, and
QtWebChannel QML runtime modules. On Ubuntu, the module packages are
`qml6-module-qtquick`, `qml6-module-qtwebengine`, and
`qml6-module-qtwebchannel`. The startup script selects the KDE host on
KDE Wayland.

Open PoE2's passive skill tree with the in-game control. You can also
start OverExile before the game opens. The overlay appears when it
detects a fresh passive-tree frame. It stays visible when focus moves
to another monitor. Closing the tree or minimizing the game hides it.
Opening the native Character or Inventory window does not close the
overlay. Tree highlights stay within the exposed passive-tree area.

### Controls

- **OverExile:** open the configuration button beside Compare on the
  Solved Exile toolbar. Its menu contains the overlay-specific options.
- **Report bug:** select this button in OverExile settings to open the
  [GitHub bug-report template](https://github.com/badhex/OverExile/issues/new?template=bug_report.md)
  in your browser. This action does not send logs or saved builds.
- **PoE1:** disabled inside OverExile until its PoE1 adapter is available.
- **Builds:** use the real website's build selector. The first launch
  can import the saved Firefox library and open its active build.
  For Chrome, Chromium, Edge, Opera, or a different Firefox profile,
  use the [browser export companion](browser-import/README.md).
  If necessary, select your saved build once. Imported or edited unsaved
  builds also work once their current calculation matches the visible
  planner. OverExile does not reuse an older saved build during a switch.
  Live and PTR builds use their own planner state. OverExile remembers
  the last opened realm and keeps its announcement banner and controls.
- **Paste a build:** open the site's Import section and choose
  **Paste a build**. The input field receives focus, so you can use
  Ctrl+V or Command+V immediately. OverExile does not read the clipboard.
- **Sign in:** open Solved Exile's Settings and choose Sign in. The real
  provider page opens in a separate native browser window. The game overlay
  releases input until you return or close the sign-in window. Both views
  use the same isolated site profile; OverExile does not read or transfer
  credentials, authorization codes, or session tokens. Some identity
  providers may refuse embedded browsers. Use another supported sign-in
  provider if that occurs; OverExile does not bypass provider restrictions.
- **Actual allocation:** the in-game tree stays fully click-through.
  Pan, zoom, or allocate with PoE2's usual controls. Cyan marks missing
  planned nodes and paths. Red marks incorrect allocations and paths.
  Matching or unverified nodes have no highlight by default.
  The detector can verify an allocated node from its gold frame, even
  if a jewel allocates the node without a connecting path.
  A dim metal frame with a visible inset emblem can also confirm a
  missing node when a connecting path is too short to measure.
  Red and completed paths require their own visible connection evidence.
  Class and ascendancy replacements use the official shared positions
  for main-tree comparison. A matching position does not prove equal bonuses.
  The OverExile menu contains a separate reference for the planned ascendancy.
  It shows the selected locations, not the actual allocations on a different wheel.
  Native game tooltips are excluded from allocation evidence and drawing
  so their borders cannot count as allocated passive paths.
  The native side controls identify the open tree even if a tooltip hides the title.
  If OverExile cannot verify the tooltip bounds, the planner stays visible and only the native highlights pause.
  Verified allocations remain available briefly when a node moves behind
  the native HUD or offscreen. The overlay clips visible path and node
  fragments at those boundaries instead of removing the whole connection.
  Established evidence is retained through tooltip transitions, while
  recently uncertain evidence is discarded. Comparison scans run more
  frequently during camera movement.
- **Allocated: Off/On:** also shows correctly allocated nodes and paths
  in soft cyan when On. OverExile remembers this preference.
- **Node power:** use the site's real Node power button and metric controls.
  OverExile projects the site's dots, percentage labels, and marker rings
  onto PoE2's tree. The game tree remains visible and click-through.
- **Search nodes:** type into the site's tree search field. Actual
  allocation draws hollow coral rings around matching visible passives,
  independent of build-comparison colors and Node power. Clear the
  search to remove the rings immediately.
- When the inspector is collapsed, Actual allocation keeps the search
  and Node power controls away from the right edge of the game.
  Toolbar tooltips can extend beyond the toolbar without blocking clicks
  on the game tree.
- During full page navigation, OverExile removes the old website crops.
  The game stays visible until the new page provides its own layout.
- **Planning:** show the real, fully interactive Solved Exile planner.
  Use all its tree tools, allocation controls, Items, Skills, Config,
  Calcs, and dialogs. The game tree does not receive planner clicks.
  When the game camera is verified, OverExile starts the planner at its
  current pan and zoom. A short alignment step blocks game-tree clicks.
  Choose **Actual allocation** to return to the click-through game overlay.
  OverExile then aligns the hidden planner to the current game camera.
  It does not move the game camera or change the build to align views.
- **Tree:** in Actual allocation, return from other site tabs to the
  in-game tree. In Planning, stay in the interactive site planner.
- **Ctrl+K:** opens Solved Exile's real search palette. The desktop
  shortcut is registered only while the expanded overlay is ready and
  PoE2 or OverExile has focus. It does not send the shortcut to the game.
  Hide the overlay or focus another app to release the shortcut. A
  shortcut already owned by another application remains unchanged.
- On supported KDE sessions, OverExile prepares the fullscreen game's
  stacking before it takes keyboard focus. The desktop panel stays behind
  PoE2 during overlay interaction. OverExile restores the original window
  stacking flags when interaction ends. It does not hide desktop panels
  globally.
- **Hide:** collapse the panels and highlights into a small
  **Show OverExile** button. The rest of the game remains click-through.
  Click the button to restore the overlay without reopening the tree.
- **Quit:** close OverExile; the game continues running.

The current site build and local edits remain in OverExile's separate
browser profile. The Qt and Wry browser engines keep separate local stores.
OverExile does not modify source browsers or copy login tokens, cookies,
or unrelated site data. The Firefox importer uses a read-only copy of the
origin-specific database. The live site recalculates the imported build.

### Import builds from other browsers

Chrome, Chromium, Edge, and Opera share the [browser companion](browser-import/README.md).
Load the companion in the profile that contains your saved builds.
Open Solved Exile PoE2, select **Prepare build export**, then
**Save build file**. Save your work in OverExile and quit it.
Start OverExile with `--import-builds` and the exported JSON file.
Firefox also supports this procedure.

The companion uses the browser's user-triggered active-tab permission.
It reads only the local saved-build library and matching active selection.
It does not inspect the shared Chromium storage database or require login.
The file contains complete saved build codes, not drafts or account data.
OverExile merges the file with its existing saved library.

### Useful command options

```bash
./scripts/run.sh --help
./scripts/run.sh --inspect
./scripts/run.sh --reimport
./scripts/run.sh --import-builds ~/Downloads/overexile-local-builds.json
./scripts/run.sh --no-native-guide
./scripts/run.sh --firefox-profile /path/to/firefox/profile
./scripts/run.sh --build-planner "/path/to/My Games/Path of Exile 2/BuildPlanner"
./scripts/run.sh --planner-only
./scripts/run.sh --version
./scripts/run.sh --no-auto-update
```

- `--inspect` reports the window, import availability, public graph, and
  native guide path without opening a browser or writing a guide.
- `--reimport` explicitly refreshes builds from Firefox; the library is
  merged by ID and saved timestamp.
- `--import-builds FILE` merges the selected browser export once.
  It keeps the current active build and more recent saved copies.
- `--focus-only` optionally hides the overlay when neither the game nor its panels own focus. The default does not require game focus.
- `--backend qt` selects the KDE native helper; `--backend gtk` selects
  the GTK/Wry backend explicitly.
- `--version` prints the application version without opening the overlay.
- `--no-auto-update` disables automatic checks and restarts for that run.
- `--start-paused` starts with the overlay hidden until you resume it
  from the native tray.
- `--planner-realm live|ptr` overrides the last opened planner realm.
  Manual checks remain available in the tray menu.

## Windows and macOS (build from source)

The Rust desktop frontend uses Wry/Tao, with WebView2 on Windows and
WKWebView on macOS. The portable capture adapter uses native desktop
window enumeration and capture via XCap. Use the windowed or borderless
game and run:

```sh
cargo build --release
cargo run --release
```

Windows requires the official Microsoft WebView2 runtime and the
Microsoft C++ build tools. macOS requires the Xcode command-line tools
and normal screen-recording permission for the application.

**Windows/macOS backends are experimental.** Native Windows and macOS runtime behavior must still be verified on
those systems, including Retina/mixed-DPI positioning, focus, screen lock, and
click-through timing (the portable adapter uses pointer-region polling). The native Rust source is platform-gated; Linux
validation does not imply tested compatibility on another OS.

## How the overlay works

1. It observes the game window and its rendered pixels through desktop
   APIs. It does not read game memory, hook its renderer, simulate game
   input, or attach an injected layer.
2. The Rust visual matcher detects the passive screen, then registers the
   visible node pattern against GGG's public 0.5.5 graph. Sparse
   frame-to-frame tracking follows ordinary motion at near-refresh rates;
   independent geometry checks clear stale or uncertain transforms.
   On Linux, XRender can sample the displayed game window before MIT-SHM
   copies the pixels. The fallback uses the same pixel coordinates.
   Full registration runs on a background worker. It follows recent
   captured frames and verifies the current frame before drawing again.
   A separate worker reads allocation evidence. Camera tracking does not
   wait for this worker. Dense sampling of thin connection lines keeps
   confirmed differences stable across small camera position changes.
   Icon brightness is measured relative to the fractional registered
   center. Uncertain observations cannot indefinitely renew an old
   allocation confirmation.
3. A small site adapter observes the real planner's active selection and
   corresponding calculated node list, and reports live panel bounds.
   The native window limits mouse input to those bounds in Actual
   allocation mode. Planning shows the original website and its normal
   input surface. The KDE
   browser host displays only the measured visual regions. A separate
   native drawing window replaces its entire transparent frame on each update.
   The drawing window discards superseded camera frames instead of rendering
   a queue of old positions.
   It projects live planner pixels and comparison paths without retaining
   old pixels. Node power uses an extracted transparent image of the site's
   real calculated effect, with a separate camera registration.
   The KDE renderer retains the full-resolution effect and skips
   transparent image regions. It copies only the affected surface
   regions, including cleared pixels from the preceding frame.
4. The optional native guide exporter updates one owned
   `OverExile.build` file in PoE2's documented BuildPlanner directory.
   It leaves other files alone. The game's own guide-selection behavior
   varies by client version; the desktop registration does not depend
   on a second game-side selection.

The public graph is downloaded on first run and verified against its
pinned SHA-256 digest. No game artwork is bundled.

## Current boundaries

- The first implementation targets PoE2's live **0.5.5** tree geometry
  (Solved Exile tree data version 5). A different tree patch or preview
  tree disables comparison until matching public metadata is available.
- The comparison covers main-tree playable nodes and explicit public
  replacement positions. Obscured, ambiguous, off-screen, or unsupported
  nodes without recent verified evidence remain unknown.
  The detector confirms unallocated nodes from an inactive frame or a muted icon with dim connections.
  The planned ascendancy diagram is a reference, not a live-wheel comparison.
- Large pans/zoom changes can require re-registration. Capture continues
  during that search. Marks clear if the current geometry cannot be
  verified rather than remain at stale positions.
  Reopening the same game window can reuse its last verified camera
  as a search seed. If the application first starts at an extreme zoom
  with insufficient visible geometry, zoom out once to establish alignment.
- Mode switches use the current game view as the camera reference.
  OverExile verifies the site's new camera before exposing an aligned
  planner. If alignment is unavailable, the planner opens after a short
  timeout. The game camera and allocation controls are not automated.
- Node power projects the website's rendered effect for DPS, Defence,
  and Both. OverExile does not calculate its own node-power scores.
  If the site changes the effect renderer or the geometry is uncertain,
  OverExile omits the effect instead of showing a misaligned result.
- In Actual allocation, search uses the site's visible result IDs when
  available. Otherwise, it matches the active query against public node
  names and stats. Counts can differ from the site's own search engine.
  Planning shows the site's complete visual effects and tools directly.
- Linux currently captures Proton/XWayland game windows. Native Wayland
  games and compositors without layer-shell need a separate authorized
  screen-capture/overlay adapter.
- PoE1 remains a future game adapter.

## Tests

```bash
source scripts/env.sh # Linux local dev dependencies, if used
cargo test
cargo test --no-default-features --lib
node --test tests/bridge.test.cjs tests/browser-import.test.cjs
./scripts/build-kde-overlay.sh
ctest --test-dir target/kde-overlay --output-on-failure
python3 native/kde-overlay/test_protocol.py
# Check sampled XRender capture against exact pixel decimation (Linux).
xvfb-run -a cargo test --release --bin overexile scaled_shm_matches_exact_decimation -- --ignored
# Check Ctrl+K consumption/release with a dummy window on isolated X11.
OVEREXILE_TEST_HOTKEY_XVFB=1 xvfb-run -a cargo test --release --bin overexile x11_shortcut_consumes_only_while_registered -- --ignored
```

For Linux browser interaction tests, run:

```bash
GDK_BACKEND=x11 xvfb-run -a /usr/bin/python3 tests/bridge-webkit.py
native/kde-overlay/test_virtual_wayland.sh
native/kde-overlay/test_browser_alpha.sh
native/kde-overlay/test_browser_alpha.sh --pixel-quality 1.25
native/kde-overlay/test_browser_alpha.sh --real-site
native/kde-overlay/test_fullscreen_focus.sh
OVEREXILE_TEST_FOCUS_STALL=1 native/kde-overlay/test_fullscreen_focus.sh
native/kde-overlay/test_clipboard_focus.sh
```

The virtual-compositor tests require KWin, Spectacle, Xvfb, and the Qt
runtime. They use disposable profiles, not the user's live build.
The real-site test requires network access. Pixel-quality tests accept
scale factors `1`, `1.25`, and `2`.
The fullscreen focus tests use a separate KWin/XWayland session with
synthetic game and desktop panel windows.
The clipboard focus test requires `wl-copy` and `wl-paste` from `wl-clipboard`.
It nests KWin inside private Xvfb to test real keyboard focus, repeated
site imports, and native copy/paste using only disposable fixture text.

Use `cargo run --release -- --capture /tmp/poe2.png` for an explicit
development capture of the game window. Screenshots and local build
data should not be committed.

## Release maintenance

Keep the version in `Cargo.toml` and `Cargo.lock` in sync. Activate the
[workflow templates](docs/release-workflows/) with a credential that has
Workflows write permission. Once active, a main-branch commit with the
exact marker `[release v0.2.0]` starts the native release workflow for
that version. Maintainers can also dispatch **Native release** with a
matching version from GitHub Actions. Ordinary pushes and pull requests
run the separate CI checks.

The workflow creates an unpublished progress draft, builds and tests on
native Linux, Windows, Apple Silicon macOS, and Intel macOS runners, then
attaches all four archives and `SHA256SUMS`. Only a complete verified set
is published. Failed builds leave the draft unpublished with the platform
status; another release-marked commit can retry it before a tag exists.
Existing published releases and tags are not replaced.

To package a local Linux build for testing, use
`scripts/package-release.py package` with the built Rust executable and
native KDE helper. The script checks the executable format/architecture,
includes only the public documents and named binaries, and runs `--help`
without accessing the game or browser profile. The Windows package includes
the official WebView2 SDK loader's redistribution license and notices.

## Source layout

- `src/build.rs`: browser import, versioned passive data, native guide.
- `src/build/browser_bundle.rs`: portable browser build file validation.
- `browser-import/`: origin-limited WebExtension exporter.
- `src/vision.rs`: rendered-tree recognition, registration, comparison.
- `src/vision/power.rs`: geometry registration for the site's power render.
- `src/overlay.rs`: IPC validation, input regions, visibility rules.
- `assets/bridge.js`: the real site's thin overlay adapter.
- `src/platform/`: desktop capture and native input/focus integration.
- `src/desktop.rs`: portable application controller and Wry presentation.
- `src/desktop/planning.rs`: projection, allocation comparison, and planning.
- `src/desktop/camera.rs`: logical camera conversion and bounded site alignment.
- `src/desktop/motion.rs`: asynchronous allocation evidence and motion cache.
- `native/kde-overlay/`: KDE LayerShellQt/WebEngine presentation adapter.

References: [GGG build planner format](https://www.pathofexile.com/developer/docs/game#buildplanner),
[GGG official PoE2 passive data](https://github.com/grindinggear/poe2-skilltree-export).
OverExile is an independent companion, not affiliated with Grinding Gear
Games or Solved Exile.

## License

OverExile is distributed under the [MIT License](LICENSE). The release
contains OverExile's source and executable code, not copies of the
game's artwork or the Solved Exile website.
