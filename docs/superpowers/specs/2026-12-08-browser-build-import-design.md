# Browser build import

OverExile must make locally saved Solved Exile PoE2 builds available from
Chrome, Chromium, Edge, Firefox, and Opera on the desktop platforms it supports.

## Approach

- Direct profile database access is compatible with the existing Firefox
  origin-specific importer. Chromium-based browsers instead store multiple
  origins in a shared database; copying that database is unnecessary.
- A browser companion using the supported WebExtensions API can read the
  current profile's explicitly selected Solved Exile page while the browser
  is open. Native messaging would add installation and OS-specific registration.
- **Use a portable user-exported build file.** Keep Firefox's current direct
  import. Bundle a small, unpacked Manifest V3 companion for the other browsers
  (also usable in Firefox). Its action is explicit and needs no network or
  background process. A new desktop command imports the file and restores the
  selected local saved build when its source still matches.

## Constraints

- Only the exact HTTPS Solved Exile origin, PoE2 routes, and top-level pages.
- Only code-backed local saved build rows and their verified active selection.
- No generic storage enumeration, browser credentials, account/session state,
  other-origin data, persistent host permission, remote debugging, or browser
  database copying for Chromium.
- No writes to any source browser. Exported data stays in a user-chosen file.
- Preserve ordinary build metadata and complete SEB1 build codes. Do not copy
  browser drafts, opaque calculation state, or account-only library rows.
- Validate schema, unique IDs, bounded sizes, and active-code linkage in Rust
  before seeding the isolated planner. Merge saved builds without overwriting
  newer local copies. Do not silently replace an existing conflicting active
  selection. Use the site's normal build-load action.
- Existing Firefox automatic import and command-line options remain supported.
- Package the companion in every native archive. No store submission or
  installation into a user's real browser is part of this implementation.

## Success

The same portable library file works with the Windows, Linux, and macOS
desktop code. Test the browser collector with synthetic origin storage and
test the native importer against generated and malformed bundles. Keep
selection and projection regressions covered.
