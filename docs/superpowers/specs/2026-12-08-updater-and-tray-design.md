# Release updater and native tray design

## Intent

OverExile must manage itself as a public, portable desktop application. Users
can control it even when PoE2 or the passive tree is closed. The application
checks public GitHub releases, installs a newer compatible release, and
relaunches without changing the game or the user's planner profile.

## Goals and constraints

- Support Linux x86-64, Windows x86-64, macOS arm64 and macOS x86-64.
- Keep Rust 1.90 compatibility and the existing release archive names.
- Use a native tray icon on Linux and Windows and a menu-bar icon on macOS.
- Provide show/resume, pause, update status, check now, automatic updates,
  install and restart, release page, and quit controls.
- Display a themed OverExile update-ready button beside the planner's
  header controls and a ready badge/restart action in the tray when a
  verified release is staged. The toolbar click carries a one-time
  native capability, never an archive path or release command.
- A tray pause lasts until explicit resume. It must release game-overlay
  input, projections, keyboard shortcuts, and KDE fullscreen stacking.
  Preserve a pause across an update relaunch.
- Automatic checks run in the background at startup and every six hours
  for managed installs. An available update downloads in the background.
  Automatic installation waits until the game tree and overlay are idle
  and no sign-in window or unsaved planner changes remain.
  A normal planner-only window requires an
  explicit restart. The automatic-update preference persists locally.
- An explicit check may stage an update with automatic updates disabled.
  Users may then choose Install update and restart. Never interrupt sign-in.
- Only an extracted, marked release installation can update itself.
  Development builds can check releases but cannot replace project files.
- No GitHub token, privileged install, account access, browser-profile
  changes, game input, or changes to system-wide settings.
- A private/missing repository, missing platform asset, failed download,
  incompatible archive, or denied write access leaves the running app usable.
- This work does not publish a new release or make the repository public.

## Approaches

1. Replace the executable in place. This is simple but unsafe for the
   dependent KDE helper, WebView2 DLL, and signed macOS bundle. Rejected.
2. Adopt a new installer framework or a permanent version-switching
   launcher. This changes the portable distribution and install locations.
   It also complicates macOS application identity. Deferred.
3. **Selected:** keep the existing release bundles. A background worker
   downloads and validates the entire platform archive. A small packaged
   Rust updater runs from a private sibling staging directory. It waits for
   the application to exit, swaps the managed bundle, and relaunches it.
   Preserve the previous bundle and restore it if replacement fails.

For the tray, use tray-icon 0.26 with the KSNI backend on Linux. KSNI does
not need GTK's event loop, so the same Rust tray works with the Qt helper
and the Wry app. Windows and macOS use the native menu implementations.
This avoids a new Qt widget dependency or AppIndicator system package.

## Release trust and install boundaries

Use the fixed public endpoint for `badhex/OverExile` latest stable release.
Require a strict newer `vMAJOR.MINOR.PATCH` tag and the exact platform archive:
`overexile-{tag}-{platform}.tar.gz` on Linux or `.zip` elsewhere. Require
its SHA-256 entry in the release's `SHA256SUMS`. Also match the GitHub asset
digest when supplied. Use HTTPS only, bounded network time and file sizes,
no curl user config or credentials. These checks trust the repository's
published release, not an independent publisher signature.

Extract only regular files/directories with safe relative paths into a
private sibling workspace; reject symlinks, special files, duplicate paths,
path escapes, and excessive sizes. Verify the complete release before any
install action. Do not execute downloaded code before verification.

Each release contains `overexile-release.json` at the portable folder root,
or `Contents/Resources/overexile-release.json` inside the macOS app. Schema:
`{"schema":1,"version":"0.1.0","platform":"linux-x86_64","files":[...]}`.
`files` is the sorted inventory of all regular files relative to the install
root, excluding the marker itself. The manifest must include the main
executable and `overexile-updater` (both `.exe` on Windows), the KDE helper
on Linux, and WebView2Loader.dll on Windows. The macOS paths are under
`Contents/MacOS/`; sign the helper and the whole app after writing the marker.
The macOS archive can contain a release wrapper and AppleDouble metadata;
only the verified app bundle replaces the installed app.

The marker, running executable location, platform, and exact inventory
identify an installation. Refuse an automatic directory swap if unexpected
files, symlinks, or an incompatible marker are present. This protects users'
files and source trees. Hold a shared, install-specific lock outside the
bundle while any managed app instance runs. The worker takes the exclusive
lock before swapping, and never stops other processes.

The staged worker uses a private JSON ticket with checked paths, versions,
platform and relaunch arguments. It runs outside both installed and staged
bundles. On replacement failure restore the original bundle and relaunch it;
keep diagnostic information and the previous bundle for recovery. Relaunch
with the same profile/backend options, without repeating one-time imports or
an immediate automatic update check. Confirm native controller initialization
with a one-use acknowledgment in the private workspace. Early exit without an
acknowledgment triggers rollback. A running but unconfirmed replacement keeps
both bundles and reports an uncertain result; never terminate it. Do not
replace a system installation
that needs elevation. Mac updates preserve the packaged bundle and its
signature; production publisher signing/notarization remains a separate
release-maintainer responsibility.

## Presentation and lifecycle

A Rust update manager owns a bounded background check/stage job, persistent
update preference, ready update, and status for the tray. Only the native
controller can initiate installation. A trusted toolbar click requests a
restart with an opaque capability issued for the staged release. The
website bridge never receives an install path or release command. Network
and archive work do not run on the
capture/GUI thread. Both desktop controller loops poll tray actions and
update results. Create the macOS tray after the main event loop starts.

On installation, stop native input and hotkeys, hide the overlay, close the
owned browser/helper normally, and release the profile and installation locks
only after native teardown. The worker waits
for the install lock, replaces the whole bundle, and starts the new app.
No browser data is part of the release bundle.
