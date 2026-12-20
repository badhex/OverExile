# Guide changes and Undo

OverExile players should be able to see why a tracked guide changed and get their own build back if an update goes badly. Keep **Update guide** beside **+ New**. One click still replaces the open build under its existing library name and ID. Reviewing the changes is optional. Never open an extra menu, choose a different build, create a copy, or decide what to do with unsaved edits on the player's behalf.

## What players see

In **Settings → OverExile → Build guide updates**, offer **View changes** when the tracked source has a newer revision. Show the latest successful update's summary here after it is applied. Label the two views separately if both exist. An example for a full guide follows.

```text
Update available    [View changes]

Late Gear
  Spark now links to Arcane Tempo instead of Scattershot
  Passives   3 added, 1 removed
  Equipment   Boots changed
Guide notes changed
```

The normal success notice gains **Undo last update** alongside **Dismiss**. Dismissing it leaves Undo in the same settings section across restarts. Undo restores the previous saved contents to the same entry, including personal edits, loadouts and Notes. It restores the tracking state that belonged to those contents. The newer guide is still available to apply. A second successful update replaces the one restore point. Undo does not introduce Redo, a version browser, a merge editor or an automatic update feature.

## Approaches

- Comparing each incoming guide with the player's current build is easy to explain as a build comparison. It can wrongly attribute a player's local gear swaps or Notes edits to the publisher.
- Keeping a publisher summary and a separate copy of the player's saved build costs more local space. It answers both questions accurately. The summary describes publisher changes and the saved copy is what Undo restores. This is the proposed approach.
- Solved Exile's own Versions view can help with manual recovery. It doesn't by itself identify a particular OverExile update or recover the tracked revision. Use the existing in-place importer and normal Save for both operations.

A disposable PoE2 device build accepted its earlier saved `SEJ1` code through the existing importer. It returned to the earlier loadout under the same name and ID. In a separate **Save, then load** check, the edited save remained the active saved code while the replacement was still unsaved. Read it at that point, before issuing Save. Cloud saves and other formats need their own checks.

## How comparison works

Use the normalized author document already produced in Rust for guide revisions. Summarize only the tracked full guide or selected variant. Keep the existing revision algorithm and check schedule. Background checks remain lightweight and never download an extra build for a preview. Produce a bounded, versioned summary at import and application, and on a requested preview. An existing tracked guide may also acquire its baseline when a successful check returns the exact applied revision. Never substitute the latest version for a missing older one.

Match stages by unambiguous names or stable source identities. Compare passive allocations, skill groups and their linked supports, equipped items by slot and Notes. Count added and removed nodes, name changed gems and slots, flag changes to Notes without showing private text, and list added or removed stages. Ignore generated IDs, XML attribute ordering and the tracking URL. Avoid guessing pairings for ambiguous or renamed stages. Report remaining changes, such as a title or unsupported configuration change, in plain language. Bound long lists and indicate when more changes exist.

A first **Apply guide** or a link recovered from Notes can lack a prior publisher snapshot. Show that a detailed comparison will be available after a baseline is captured. Undo still protects the previous saved build. A preview never marks a revision applied. Fetch the latest source again on update and derive the final summary from what actually saved. Discard stale results when the build, link, variant or revision changes. Use the existing overlay translations, keyboard controls and status messages. Render all guide text as text.

## Protecting the player's build

Keep history in a separate OverExile IndexedDB store in the current browser profile. Keep one confirmed restore point per tracked build plus a temporary entry during a replacement. Use the existing realm, library scope, build ID and tracking identity, and validate the source URL, game and target. Keep build codes out of guide requests, logs, telemetry and the tracking URL. The player's normal Solved Exile Save still uses the selected device or cloud library. Stop tracking or replace the link to clear its history. Ignore orphaned records after a profile or account change.

1. On **Apply guide** or **Update guide**, verify the active saved source against the open document and obtain its complete restorable code. Use the linked device library record or verified active code, including a complete cloud bundle when available. A revision, source fingerprint or partial calculation cannot restore a build. Stage the original saved code and prior tracking state locally before handing the update to the importer. Reject an ambiguous or changed build. If no usable backup can be secured, keep the original open and explain how to save or reopen it and retry.
2. Let Solved Exile handle unsaved changes. **Cancel** and Escape leave the previous history intact. **Discard** retains the last saved version for Undo. **Save, then load** must capture the newly saved version before the new guide is saved over it. Recheck the same build and tracking identity around asynchronous work. Retain recovery data if an operation is interrupted after the planner starts replacing the document.
3. Promote the staged backup and new summary only after the planner confirms saving the replacement under the original ID with the guide URL on the first line of Notes. Bind Undo to the exact saved result. A failed import or save must never advertise successful application or consume a previous valid restore point. Reconcile interrupted writes against the verified active save on restart. If the outcome is ambiguous, show a recovery message and leave the build alone.
4. Undo requires the same tracking identity, the matching saved result and a clean, settled open document. If the player made later edits or another tab changed the saved build, explain why Undo is unavailable. Never overwrite those edits. With the guard satisfied, use the same current-build importer without contacting the guide publisher. Consume the restore point only after confirming the restored save. Restore the old applied revision, selection and comparison baseline while retaining the newest valid check. Undoing the first application returns to **Apply guide**.

## Acceptance checks

- Exercise both games, full and single-variant guides, live and PTR separation, local and cloud identities, missing baselines and title-only changes. Verify that a private Notes edit never appears as a publisher change.
- In a disposable planner profile, update and undo a multi-stage build. Verify ID, name, source URL, Notes, gear, skills, passives and active stage. Restart between update and Undo. Verify that the destination picker never becomes visible and that Undo works without a publisher response.
- Test cancellation, discard, save before load, concurrent changes, a second update, relinking, unsupported snapshots, storage failure and interruption. A stale action must never write to another build.
- Keep the existing polling, import and localization tests green. Build and run the development version locally for hands-on testing.

Exact summary encoding, size limits within existing build-code bounds, storage cleanup and test fixtures are implementation details. Missing gems, passive guidance, stage transitions and the progression checklist remain separate follow-up work.
