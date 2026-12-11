# OverExile Local Build Export

This companion transfers code-backed local Solved Exile builds from
your current browser profile into OverExile. No account sign-in is required.

## Install in your browser

For Chrome, Chromium, Edge, or Opera, open the extensions page:

| Browser | Extensions page |
| --- | --- |
| Chrome / Chromium | `chrome://extensions` |
| Microsoft Edge | `edge://extensions` |
| Opera | `opera:extensions` |

Enable the browser's normal developer mode and choose **Load unpacked**.
Select this `browser-import` folder, which contains `manifest.json`.
The companion is supplied as local source; it is not a published store extension.
Do not change managed-browser security policies to install it.

Firefox already supports OverExile's automatic local profile import.
For a portable file from a particular Firefox profile, you can also load
this companion temporarily from `about:debugging#/runtime/this-firefox`
with **Load Temporary Add-on**. Select `manifest.json`. This unsigned
temporary installation lasts for the current browser session.

## Export and import

1. Open the planner for the game you want to export in the browser profile that contains
   your saved builds. [PoE1 planner](https://app.solvedexile.com/poe1) · [PoE2 Live planner](https://app.solvedexile.com/poe2)
2. Save your intended builds to the site's local build library. Open the
   OverExile Local Build Export toolbar action.
3. Select **Prepare build export**, then **Save build file**. The browser saves
   `overexile-local-builds.json` to the location you select or Downloads.
4. Save any work in OverExile and quit it. Start OverExile with the exported
   file. Use its actual path, for example:

   Linux:
   ```sh
   ./overexile --import-builds "$HOME/Downloads/overexile-local-builds.json"
   ```

   Windows PowerShell, from the release folder:
   ```powershell
   .\overexile.exe --import-builds "$HOME\Downloads\overexile-local-builds.json"
   ```

   macOS, from the extracted release folder:
   ```sh
   ./OverExile.app/Contents/MacOS/overexile --import-builds "$HOME/Downloads/overexile-local-builds.json"
   ```

   From the source repository on Linux, use `./scripts/run.sh --import-builds FILE`.

OverExile merges saved builds into the matching game's planner library. It keeps
the current active build and more recent saved copies. If a different code
conflicts with the active build, OverExile keeps the active copy.
On an empty profile, it opens the exported active build when the code matches.
Otherwise select the desired build from the site's build selector.
The merged library limit is 2 MiB or 1,024 saved builds. If an import exceeds
the limit, OverExile keeps the existing library and reports the error in its
settings. Use smaller exports or the site's individual build import.

Repeat this procedure for another browser profile to merge its library.
Ordinary subsequent launches do not reapply the export.

For a PoE2 build, the desktop app sets the saved guide for a single configured character or the one named by `--guide-character`. Check **Passive Skills → Build Planner → Active Build** if the game is already running. The app keeps `OverExile.build` in sync with the imported build and stage. In PoE1, OverExile draws the planned path on the game tree. [Passive-tree guidance](../docs/user-guide.md#actual-allocation-and-planning)

## What transfers

The companion reads the selected game's device library and local active-build record after
you click its action. It supports both current IndexedDB libraries and older localStorage
libraries. It exports the complete saved Solved Exile or compressed Path of Building codes, supported
build metadata, and a matching code-backed active selection. It does not
copy unsaved drafts, browser-only history or folders, account libraries,
calculation caches, cookies, logins, or other sites' data. The exported file
contains your private build data; keep it in a location you trust.

The browser companion uses the standard user-triggered active-tab scripting
permission. There are no persistent host permissions, background scripts,
network requests, or source-browser writes.
