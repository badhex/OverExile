<h1 align="center">
  <img src="assets/overexile-banner.svg" alt="OverExile — Live build guidance for Path of Exile" width="1000">
</h1>

<p align="center">
  <a href="https://buymeacoffee.com/yw8bg7mau">
    <img src="assets/buy-me-a-coffee.png" alt="Buy me a coffee" width="200">
  </a>
</p>

OverExile brings the live [Solved Exile planner](https://app.solvedexile.com/) into Path of Exile. See build calculations, notes, and passive-tree guidance alongside the game.

OverExile selects the Solved Exile planner and build Library for the active game. PoE1 uses OverExile’s planned-path highlights. PoE2 uses its in-game Build Planner.

**[Download](https://github.com/badhex/OverExile/releases)** · [User guide](docs/user-guide.md) · [Report a bug](https://github.com/badhex/OverExile/issues/new?template=bug_report.md)

## Features

- **[Find your next PoE2 upgrade](#upgrade-guidance)** in **Guidance** beside **Notes**. Solved Exile tests gear, gems and passive points on a copy of your current character. Pick **DPS**, **Defenses** or **Best of both** to rank the changes.
- **[Get a path recommendation](#path-guidance)** for your next passive points in PoE1 or PoE2. Compare routes by damage, defense or both, then follow the numbered gold rings in game.
- **[Compare your current PoE2 character](#current-character-comparison)** with a guide in the **Skill DPS** panel. See the difference for each stat and hover over a value to inspect the calculation.
- Use Solved Exile’s calculations, build selector, inspector, history, notes, items, and skills. In PoE2, OverExile automatically writes your active guide to `OverExile.build` for the in-game Build Planner.
- Open the **[Items overlay](#items-overlay)** or **[Skills overlay](#skills-overlay)** with one click to see your build’s gear or gems beside your in-game inventory or skills. PoE2 uses the same `.build` file to suggest skill and support gems in **Gemcutting**.
- Select **Trade** on an item in your build guide to search for it on the official trade site.
- **Actual allocation** shows verified off-build allocations in red.
- Use the **Game tree** switch to move between editing your build in the planner and viewing your character’s **Actual allocation** in game.
- See Solved Exile’s **Node power** for **DPS**, **Defence**, or **Both**, along with node search highlights, directly on your passive tree.
- The **[build importer](#build-importer)** accepts public build guides for the active game. Select **?** in the import screen to see supported sites and link types. You can also import saved builds from Firefox, Chrome, Chromium, Edge, and Opera.
- **Desktop integration** includes system tray controls and verified automatic updates.

OverExile uses rendered game pixels and public tree data. It does not read game memory, inject code into the game, or automate gameplay.

## In action

### Upgrade guidance

In [OverExile 0.7.7](docs/releases/v0.7.7.md), select a PoE2 guide loadout and open **Guidance** beside **Notes** on the right. Choose a priority to see which single change would help your character most.

<p align="center">
  <img src="docs/screenshots/overexile-guidance.png" alt="Ice Shot with Best of both selected. Cultist Bow leads at +60.89% DPS. Plate Belt adds 11.13% EHP." width="380">
</p>

For this Ice Shot character, Solved Exile estimates that switching to **Cultist Bow** would raise DPS by **60.89%**. If you need more effective hit points (EHP), **Plate Belt** offers the largest defensive gain shown at **11.13%**.

Use the diagonal arrows beside **Refresh now** to open the full-screen checklist. Mark upgrades **Done**, **Dismiss** changes you want to skip, or **Restore** them later. Refresh after changing your gear, gems or passives. [How Guidance ranks upgrades](docs/user-guide.md#choose-your-next-poe2-upgrade)

### Path guidance

In [OverExile 0.7.6](docs/releases/v0.7.6.md) or later, open the passive tree (default **P**) and choose **Game tree**. On the card below **Passives**, select **DPS**, **Defenses** or **Best of both**. OverExile uses Solved Exile’s calculations to recommend the route with the greatest estimated gain per passive point.

With **DPS** and **On build** selected, OverExile recommends **Coming Calamity** for this Ice Shot build. Solved Exile estimates **+15% DPS** for the full six-point route.

<p align="center">
  <img src="docs/screenshots/overexile-path-card.png" alt="Coming Calamity, 6 points left, +15% DPS. The first passive is Attribute." width="293" align="middle">
  &nbsp;
  <img src="docs/screenshots/overexile-path-steps.png" alt="Five gold rings trace the route from 1 at the bottom through 2 and 3 to 4 and 5 on the right." width="260" align="middle">
</p>

Start at the gold **1**. In this example, the first passive is **Attribute**. OverExile numbers up to five steps at a time and updates the route as you spend points in game.

**On build** follows the current guide stage. Switch to **Off build** to explore nearby notables outside it. Your saved build and in-game guide stay unchanged.

[View the full Ice Shot tree](docs/screenshots/overexile-path-guidance.png) · [How recommendations work](docs/user-guide.md#follow-a-route-to-a-notable)

### Current character comparison

Connect your Path of Exile account under **Builds → Import**. Open the PoE2 passive tree and select a guide. The **Current** column shows how far your active character is above or below the guide for the selected skill and weapon set.

![OverExile on the PoE2 passive tree. The Thrashing Vines guide shows 32,663 Skill DPS and the Current column shows −22,261.](docs/screenshots/overexile-current-character.png)

In this example, the guide deals **32,663 DPS**. The red **−22,261** means the character deals **10,402 DPS**. Hover over a cell to see the character’s total and available calculation steps. Click to keep the details open.

OverExile saves the character separately in **My builds → This device**. After switching characters, open **Settings → OverExile → Current character** and select **Refresh now**. If the account still reports your previous character, choose the new one from the list. [How the comparison works](docs/user-guide.md#compare-your-poe2-character-with-a-guide)

### Passive tree

![Live PoE2 passive tree with OverExile build paths, calculations, and DPS Node power highlights](assets/overexile-live-node-power.png)

*PoE2 with DPS Node power and OverExile’s optional cyan path overlay.*

OverExile can select its guide for your next PoE2 launch. It uses the sole character in the game’s saved guide settings, or the character you name with `--guide-character "CharacterName"`. If PoE2 is already open, choose **Passive Skills → Build Planner → OverExile** to use it immediately.

Changing builds or stages in Solved Exile updates the same `OverExile.build` file, including weapon-set assignments. The in-game description shows the selected build name. Off-build warnings, optional allocated-node marks, search rings, and Node power come from OverExile in both games.

Expand your ascendancy wheel in **Game tree**. When your ascendancy differs from the guide’s, a small card shows the guide’s ascendancy and planned allocations. A matching ascendancy leaves the wheel clear. Turn off **Settings → OverExile → Show ascendancy card** to hide the card.

Enable **Settings → OverExile → Highlight planned passives in PoE2** to draw OverExile’s colored path alongside the in-game Build Planner. Choose its color under **Needs allocation**. The switch defaults to off.

To hide completed branches, enable **Settings → OverExile → Hide allocated passives in the PoE2 in-game guide**. The switch defaults to off. Each remaining branch keeps its first connection to the allocated tree. PoE2 draws the already-lit connections between spent nodes. OverExile keeps the endpoints of any unlit span needed to join unfinished branches in the same weapon set. Refunded nodes return to the guide as you view the tree. Solved Exile keeps your full plan.

OverExile samples the game window on a key release, mouse-button release, or vertical wheel turn. This is the default for Passives, Items, and Skills. Solved Exile preloads at the game’s window size. Open the passive tree with its shortcut (default **P**) or the mouse. The planner appears when the header reads **Passive Skills** or **Refund Passives** in PoE2, or **Skills** in PoE1. **Esc** hides it immediately. Colored node highlights appear once the captured tree is aligned. Dragging the open tree hides its colored marks until mouse-up. Moving the pointer to any edge of the game window also hides the path and Node Power. After moving back inside, release a key or mouse button, or turn the wheel to redraw them. Quick wheel turns share a single redraw at the final zoom level. Solved Exile can refresh Node Power from that same game snapshot after a passive edit or a return from Planner.

In **Settings → OverExile → Panel opacity**, use **Global opacity** to move every slider by the same number of percentage points, from 0% to 100%. You can also adjust individual panels, planner sections, toolbars, guides, menus, tooltips, notifications, and the footer. The passive tree in **Planner** stays fully opaque so the in-game tree never shows through it. The system tray’s **Reset overlay opacity** restores full visibility.

In an item inspector, **Trade** beside **Copy** opens the official trade search for both in-person and instant-buyout listings. It uses your Solved Exile trade league or the current softcore challenge league.

### Build importer

Open **Builds → Import** and choose **Import a guide** beside **Upload file**. Look for the **OE** icon. Paste a public guide URL and select **Load guide**. [Supported sites and link types](https://github.com/badhex/OverExile/wiki/Builds-and-imports#guide-import-support-by-site)

Choose **Import full guide as one build** to keep the stages together. Use the build’s loadout selector to switch stages. For one stage, choose a **Build variant** and select **Import selected variant**. Select **Save** to keep the new build.

A supported guide URL on the first line of a saved build’s **Notes** links the build to its source. OverExile checks every 15 minutes by default. When the source changes, select **Update guide** beside **+ New**.

<img src="https://raw.githubusercontent.com/badhex/OverExile/8b674d9c1535abe776b91e0a7af0e4806e596cdb9b4607f3edf0c386b0e430ce/docs/screenshots/overexile-build-importer.png" alt="Plant Druid Perfected in the importer, with options to import the full guide or its Act 1 variant" width="520">

### Items overlay

Open **Inventory** and select **Items guide** at the panel’s lower-left edge. Select a guide item to inspect its modifiers while your inventory stays visible.

![Full-screen Path of Exile 2 with the Act 1 Items guide in the center and the character’s inventory on the right.](docs/screenshots/overexile-items-guide.png)

### Skills overlay

In PoE1, open **Inventory** (default **I**) and select **Skills guide** directly below **Items guide**. In PoE2, open **Skills** and select **Skills guide** at the panel’s lower-right edge. Select a guide skill to inspect its gems and supports.

In PoE2’s **Gemcutting** window, open the **OverExile** tab to find the selected Solved Exile skill set’s gems. Open an Uncut Support Gem to see the supports linked to each skill. Switching skill sets updates the tab. Select **Skills guide** beside Gemcutting to compare the complete skill list. OverExile follows your bound Inventory and Skills keys and checks the panel title for mouse opens. PoE2’s native guide currently omits Meta gems. [PoE2 Build Planner format](https://www.pathofexile.com/developer/docs/game#buildplanner)

![Full-screen Path of Exile 2 with the character’s Skills panel on the left and the Act 4 Skills guide in the center.](docs/screenshots/overexile-skills-guide.png)

In the mouse-and-keyboard layout, the guide fits between the two game panels. When both panels are open, both guide buttons stay visible. Click either button to show its guide, or click the active button again to close it. In-game item and skill tooltips appear through the guide, and empty space in its translucent frame passes clicks to the game.

## Download and setup

Download the package for your platform from [GitHub Releases](https://github.com/badhex/OverExile/releases).

| Platform | Start OverExile |
| --- | --- |
| Linux x86-64 Flatpak | Install the downloaded `.flatpak` with `flatpak install --user ./overexile-v0.5.9-linux-x86_64.flatpak`, then open **OverExile** from the application menu. |
| Linux x86-64 | Extract the archive and run `./overexile`. |
| Windows x64 | Extract the ZIP and double-click `overexile.exe`. OverExile starts in the system tray. |
| macOS (Apple Silicon or Intel) | Open `OverExile.app` when a native archive is available. |

Linux is the primary tested platform. Windows and macOS support is experimental. The Releases page lists the builds available for each version.

1. Verify the download against `SHA256SUMS`.
2. For an archive, extract it into its own writable folder and keep the bundled files together.
3. For an archive, follow `RUNTIME.md` for system requirements. The Flatpak installer obtains its shared runtime from Flathub.
4. Start the game in windowed or borderless mode. Launch OverExile.
5. Open the passive tree and select your build in Solved Exile. In PoE2, check that **Build Planner → Active Build** shows **OverExile**.
6. Use the **Game tree** switch to change views in Classic, Workstation, or Nostalgia. In Workstation, open a **Tree** tile to see the game alongside your other docked panels. The **OverExile** version button opens **Settings → OverExile**.

OverExile uses the language selected in Solved Exile’s **Settings → Language** for its controls and guide buttons. It recognizes panel titles in the game client’s own language, so you can use a different language in each. [Language settings](docs/user-guide.md#planner-and-game-languages)

The Flatpak supports windowed or borderless X11 and XWayland games. The Linux archive also includes the native KDE Wayland helper for fullscreen stacking. From 0.5.9, the Flatpak receives signed updates through the tray, the planner’s Reload button, or your desktop software manager. Older bundles need a one-time switch to the update source. [Flatpak setup and migration](docs/user-guide.md#linux-flatpak)

The tray menu can pause or resume the overlay. The native archives also support verified updates from the tray. Save your build before you request a manual restart.

## Documentation

- [User guide](docs/user-guide.md) — installation, controls, updates, and troubleshooting.
- [Project wiki](https://github.com/badhex/OverExile/wiki) — illustrated setup, highlight colors, and in-game guides.
- [Browser build import](browser-import/README.md) — import your saved builds from any supported browser.
- [Development guide](docs/development.md) — build from source, architecture, tests, and release maintenance.

## Support

Select the bug icon beside **Reload** or **Report bug** in OverExile settings. Both open an editable GitHub report with the OverExile and Solved Exile versions, platform, game, and overlay mode filled in when available. [GitHub Issues](https://github.com/badhex/OverExile/issues)

## License

[MIT License](LICENSE). OverExile is an independent companion, not affiliated with Grinding Gear Games or Solved Exile.
