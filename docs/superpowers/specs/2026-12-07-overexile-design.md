# OverExile — design

## Intent

A Rust desktop companion for Path of Exile, starting with the running PoE2
client. Select a build in the actual Solved Exile website and see its
calculations, build selector, inspector, history, notes and planned nodes
alongside the real in-game passive tree. The player continues to control
the game normally.

## User requirements

- Load the existing saved PoE2 builds from Firefox, including the active
  build. Show the live website rather than reimplementing its calculations
  or creating a look-alike interface.
- When the passive tree is visible, place the website's left calculations,
  top build selector and right inspector/history/notes around the in-game
  tree. The center must pass pointer input through to the game.
- Selecting a Solved Exile build updates guide highlights automatically.
  Do not require the player to export/import a file or align the tree by
  hand on every build change. Reuse the game's native build guidance where
  available. Support visual highlighting and distinguish desired,
  completed and extra allocated nodes.
- Keep the complete website usable, including non-tree tabs, dialogs,
  history, editing and notes. A planner-edit mode can show the real
  website's center and receive input; game-tree mode leaves it transparent.
- Support Linux, Windows and macOS. Validate Linux/KDE Wayland first
  against the running client. Use desktop overlay windows like
  WatchersEye, not game modification. Keep PoE1 as a future game adapter.

## Approaches

1. Embed the real site at its own origin in a WebView, selectively import
   the Solved Exile Firefox build storage, and use native desktop input
   regions. Use the public GGG build-planner contract and public passive
   tree export for guidance. Match visible nodes to public coordinates
   when extra visual comparison is needed. **Selected by the user.**
2. Connect a Firefox extension to the exact tab and mirror/crop its
   rendering. This preserves the session but makes reliable interactive
   panels, native input handling, dialogs and keyboard focus much harder.
3. Recreate calculations and controls in Rust. This would duplicate the
   website, lag its updates, and would not preserve its functions. Reject.

## Architecture

- **Rust core:** versioned game adapters, configuration, bounded and
  read-only Firefox import, build extraction and validation, public
  passive graph, native build-plan export, planned/current comparison,
  screen detection/registration, and an overlay visibility state machine.
  Keep platform and webview code separate from game/build data.
- **Embedded browser:** top-level navigation to
  `https://app.solvedexile.com/poe2`, not an iframe. Each installation
  uses an isolated persistent browser store. Import only allowlisted
  build/library/selection/folder/history data and relevant UI preferences
  from a consistent site-specific database snapshot. Never import login
  tokens, cookies, browser credentials or unrelated site data. Leave
  Firefox's original storage unchanged. Import on first run or explicit
  refresh, without overwriting subsequent overlay edits implicitly.
- **Website adapter:** small origin-scoped DOM and local-storage adapter.
  Measure the actual site's header/sidebars and visible dialogs; make only
  the tree area transparent in game-tree mode. Use the site's existing
  interactions, state and engine. Observe the selected build and its
  current calculated passive list, including weapon-set information.
  Validate selection identity and wait for the corresponding calculation
  before exporting changed guides. Do not intercept unrelated website
  traffic or credentials. If UI structure is unrecognized, show the normal
  planner rather than obscure the game with an incorrectly shaped window.
- **Game adapter:** locate PoE2 using public desktop window metadata.
  Detect the passive screen from captured game-window pixels, not global
  input logging or game process memory. Hide outside the passive screen,
  on target loss, and when the game is minimized. Retain the overlay when
  the visible game loses keyboard focus. Provide optional focus-only mode.
  Permit focus for the website's actual editable controls and dialogs.
  Gracefully handle viewport/output changes.
- **Native guidance:** use GGG's documented JSON `.build` format and its
  watched BuildPlanner directory. Map numeric graph IDs to documented
  passive IDs from the matching public tree export. Generate/update one
  OverExile-owned guide atomically as the selected website build or tree
  configuration changes. Leave all other builds untouched. Do not
  simulate game clicks to activate a guide; if the client requires a
  native one-time selection or cannot hot-reload, report that limitation.
  Native guidance is supplementary: automatic desktop registration is
  the primary no-extra-action path. Never depend on manual guide activation
  or manual alignment during ordinary use; do not pretend that a native
  file has been selected.
- **Visual comparison:** register the visible tree against public node
  geometry using translation/scale and pixel features. Revalidate on pan,
  zoom, and resolution changes. Actual allocation shows confirmed missing
  nodes and paths in cyan and incorrect allocations in red. The optional
  Allocated toggle adds correctly allocated nodes and paths. Planning
  projects the live site's actual canvas pixels. Node power projects the
  site's real colored dots, labels, and rings without its grayscale
  background. Preserve other site-specific effects in Full planner mode.
  Do not claim an unexposed internal effect is synchronized. Do not label unrecognized, off-screen or ambiguous allocations
  as confirmed. Clear untrusted registration instead of showing
  misaligned or stale markers. Native guidance is a useful independent
  path when visual registration is unavailable.
- **Desktop backends:** Linux uses KDE-compatible Wayland layer-shell
  surfaces and native input regions; XWayland game-window metadata and
  window capture support the current Ubuntu/Proton setup. Windows uses
  a transparent native topmost window and WebView2; macOS uses an
  NSWindow/WKWebView desktop overlay and standard screen recording
  permission. Use conventional borderless/windowed game modes; no
  exclusive-fullscreen injection. Share Rust build logic and website
  adapter across targets. Cross-platform compile/runtime checks should
  be separated from Linux live validation.

## Interaction model

Actual allocation: the center remains the game's actual passive tree.
Visible website panels take input and other regions pass it through.
Planning intercepts verified node clicks and updates the real site plan.
Site dialogs take input while open, then restore the previous mode.
Full planner and non-tree website views can occupy the full overlay.
The OverExile configuration button lives in the site's main navigation
bar, beside Compare, with the active site's theme. It exposes the overlay
mode, allocated-node display, hide, and quit options. The embedded PoE1
switch is unavailable until a PoE1 adapter exists. Ctrl+K uses a scoped
desktop shortcut to focus the site's real search palette while the
expanded overlay or its game has focus. No keystroke is sent to PoE2.
Clicking the site's Tree tab returns to Actual allocation. Hide collapses
the overlay into a Show OverExile button. Closing the passive screen hides
the overlay. Selecting a build drives synchronization without repeated
setup steps.

## Safety and quality constraints

No game memory inspection, executable hooks, packet interception,
injection, input automation or anti-cheat workarounds. No copied game
artwork or reconstructed proprietary Solved Exile UI. Do not silently
change existing builds or browser profiles. Use public data and official
file APIs, an explicit origin allowlist, limited input regions, and
fail-closed state transitions. Do not depend on WatchersEye's game reader.
Use its desktop overlay pattern as a reference only.

## Acceptance

1. Build and launch a Rust Linux application on the current machine.
2. Import the real saved local build safely; show the working live site
   with an isolated persistent profile and its own calculations.
3. Find the running game and place the overlay on its monitor with a
   click-through tree area; preserve interactive website controls and
   a full-planner mode. Hide when the tree is not shown.
4. Extract and synchronize the selected tree to a valid native guide;
   handle changes without a new export action.
5. Validate registration/comparison against the rendered passive tree
   where the game/patch and visual evidence support it. Document actual
   confidence and limitations. Selecting the website build must trigger
   desktop highlights automatically wherever registration is reliable;
   the optional native guide must not create a required extra step. No
   false success claims.
6. Provide platform-specific build/run instructions and backends for the
   three desktop systems, with Linux tested now and remaining native
   tests explicitly identified.
