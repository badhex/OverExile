# OverExile user guide

[Back to README](../README.md) · [Upgrade guidance](#choose-your-next-poe2-upgrade) · [Path guidance](#follow-a-route-to-a-notable)

OverExile detects Path of Exile 1 and 2. If both run, focus the game you want to use. The planner and Library select that game and disable the other selector.

## Installation

Download the package for your platform from [GitHub Releases](https://github.com/badhex/OverExile/releases). See the release notes for the builds available and their test status.

Verify the download against `SHA256SUMS`. For a native archive, extract the complete archive into a separate writable folder. Keep the executable, updater, release inventory, and dependent files together.

Each native archive contains a platform-specific `RUNTIME.md` with system requirements.

| Platform | Requirements and launch |
| --- | --- |
| Linux x86-64 Flatpak | Install the bundle and open **OverExile** from the application menu. |
| Linux x86-64 | Install the GTK/WebKitGTK and Qt/KDE runtime packages listed in `RUNTIME.md`. Start `./overexile`. Keep `overexile-kde-host` beside it. |
| Windows x64 | Install the official Microsoft WebView2 Evergreen Runtime. Double-click `overexile.exe` to start it in the system tray. Keep `WebView2Loader.dll` beside it. |
| macOS 15+ | Use a native archive for Apple Silicon or Intel when available. Open `OverExile.app` and grant Screen & System Audio Recording permission. Keep the complete app bundle intact in a writable Applications folder. |

The Linux adapter supports X11 and KDE Wayland with Proton/XWayland game windows. Native Wayland game capture needs a separate adapter. Use a windowed or borderless game; the KDE host also supports Proton's XWayland fullscreen window.

Windows and macOS adapters remain experimental. Native compilation or automated tests do not establish live game compatibility. The macOS bundles use ad hoc signing, not notarization. Follow normal OS security checks for trusted downloads.

For build instructions and development tools, see the [development guide](development.md).

### Planner and game languages

In Solved Exile, open **Settings → Language** and choose the interface language. OverExile follows that choice for its own toolbar, settings, item and skill guide buttons, import forms, and tray menu. You can change it while the planner is open. The supported interface languages are English, German, French, Spanish, Brazilian Portuguese, Russian, Japanese, Korean, Thai, Turkish, Simplified Chinese and Traditional Chinese.

The separate **Game data language** setting controls names and descriptions supplied by Solved Exile. OverExile leaves build names, author notes, and guide URLs as written. For example, you can use French controls with English game data and a German PoE client.

OverExile reads panel titles in the game client’s language. Both games have matches for English, French, German, Japanese, Korean, Brazilian Portuguese, Russian, Spanish, Thai and Traditional Chinese. There are also matches for mainland Chinese client headings and for Turkish in PoE2. For example, PoE2’s German **Passive Fertigkeiten** opens the passive planner, and **Fertigkeiten** shows the Skills guide button. The instructions below use the English panel names.

### Linux Flatpak

Download the x86-64 `.flatpak` file and its matching `SHA256SUMS` from the same release. [Release downloads and checksums](https://github.com/badhex/OverExile/releases)

From its download directory, use the filename for your version. The installer can add Flathub to obtain the GNOME runtime on any supported desktop.

```sh
sha256sum --check --ignore-missing SHA256SUMS
flatpak install --user ./overexile-v0.5.9-linux-x86_64.flatpak
flatpak run io.github.badhex.OverExile
```

Use a windowed or borderless X11 or Proton/XWayland game. The Flatpak uses GTK for the overlay, including on KDE. The Linux tarball includes the native KDE Wayland helper for fullscreen stacking. On GNOME, a StatusNotifierItem tray extension makes the tray menu visible.

From 0.5.9, a fresh release bundle registers the signed OverExile update source. Automatic updates check at startup and every six hours. Flatpak may ask permission to install the first update. The tray and **↻ Reload OverExile** can switch to the new version once Flatpak verifies and installs it. You can also update through your desktop software manager or run `flatpak update io.github.badhex.OverExile`.

If you installed a 0.5.7 or 0.5.8 bundle, quit OverExile and switch its update source once, after 0.5.9 is released. For a per-user installation, run the following commands. Use `--system` in both commands for a system installation. Your planner profile stays in `~/.var/app/io.github.badhex.OverExile/data/overexile`.

```sh
flatpak remote-add --user --if-not-exists overexile https://badhex.github.io/OverExile/flatpak/overexile.flatpakrepo
flatpak install --user --reinstall overexile io.github.badhex.OverExile
```

If a future release requests additional sandbox permissions, use your software manager or `flatpak update` to review them. [Flatpak update portal](https://github.com/flatpak/flatpak/blob/main/data/org.freedesktop.portal.Flatpak.xml)

The sandbox can read PoE1 settings and write PoE2 guides in the standard Documents and Steam/Proton game-settings directories. For a custom Steam library or Wine prefix, grant the specific game settings directory. In the example below, replace the path with the existing directory on your machine.

```sh
settings="/mnt/Games/SteamLibrary/steamapps/compatdata/2694490/pfx/drive_c/users/steamuser/Documents/My Games/Path of Exile 2"
flatpak override --user --filesystem="$settings" io.github.badhex.OverExile
flatpak run io.github.badhex.OverExile --build-planner "$settings/BuildPlanner"
```

To import device-local browser builds, export them with the browser companion, quit OverExile, and pass the selected file through Flatpak’s file portal.

```sh
flatpak run --file-forwarding io.github.badhex.OverExile --import-builds @@ "$HOME/Downloads/overexile-local-builds.json" @@
```

## Use the overlay

1. Start OverExile and open either Path of Exile game.
2. Press the game’s passive-tree shortcut (default **P**). OverExile reads your saved binding, including the active PoE2 WASD or mouse layout. Opening the tree by shortcut or mouse shows the preloaded Solved Exile **Tree** tab when the header reads **Passive Skills** or **Refund Passives** in PoE2, or **Skills** in PoE1. Press the shortcut again or **Esc** to hide it. If you open the tree while Solved Exile is still loading, the overlay appears as soon as the page is ready. You can then choose another planner tab.
3. Select a build in Solved Exile's **Builds** menu.
4. Use the tree toggle on the toolbar to switch between **Game tree** and **Planner**. The overlay starts on **Game tree**.
5. In PoE2, open **Passive Skills → Build Planner** and check that **Active Build** shows **OverExile**.

OverExile follows the most recently opened supported game screen. Closing those screens or minimizing the game hides the overlay.

### Compare items and skills

In PoE1, open **Inventory** (default **I**). The lower-left edge has **Items guide** with **Skills guide** directly below it. Both guides are available while you inspect your socketed gear.

In PoE2’s mouse-and-keyboard layout, open **Inventory** and select **Items guide** just below the gold total at the panel’s left edge. In **Skills**, select **Skills guide** at the same height on the panel’s right edge. The selected section opens near the middle of the game window. Browsing the guide keeps keyboard focus in PoE2. Select a text field to type into the guide.

OverExile recognizes former PoE2 support gem names across supported guide sites. For example, **Accelerated Growth II** imports as **Malignant Growth**, **Brutality III** as **Pure Brutality**, and **Scattershot** as **Multishot I**. Full-guide imports, individual variants, and tracked updates use the current names and gem IDs in every skill set. Older saved builds also show the resolved supports in the Skills guide and the PoE2 Gemcutting filter.

In PoE2, open an Uncut Skill Gem and select **OverExile** in **Gemcutting** to see the active Solved Exile skill set. Open an Uncut Support Gem to see its linked supports. Switching skill sets updates the in-game filter. For the full skill list, select **Skills guide** beside the Gemcutting window or in the Skills panel. The guide fits on the side with more room.

Expand **Missing gems** at the top of the PoE2 **Skills guide** to compare the selected skill set with your character’s last refresh. Each skill lists the gems to cut, supports to move from other skills, and confirmed level upgrades. The count is the number of changes. The tracker checks socketed gems only. It cannot see spare gems in your inventory or stash, and the Gemcutting filter still shows the full guide.

Check the character name and refresh time above the list. After changing characters or gems, use **Settings → OverExile → Current character → Refresh now**. Changing the guide’s skill set updates the list immediately. If the guide or character data is incomplete, the tracker flags the gaps it cannot check.

OverExile reads your Inventory and Skills bindings from the active keyboard scheme (PoE2 defaults to **I** and **G**). Pressing a bound key shows or hides its guide button immediately. Opening a panel with the mouse requires its **Inventory**, **Skills**, or **Gemcutting** title to be visible. The Items guide follows the **Inventory** title even when a tooltip covers the inventory grid or equipment. Skills and Gemcutting can also use other landmarks after opening.

Click the other guide button to switch guides, or the active button to close the guide. The guide fits between open side panels. Select guide gear or gems to inspect them. Hover an item or gem in the game to read its in-game tooltip through the guide. Clicks in empty space pass through to the game.

Select an item and use **Trade** beside **Copy** to search in-person and instant-buyout listings on the official website. The search uses the selected item's base, rarity, and enabled modifiers. A unique item also includes its name. A single positive roll becomes the minimum. Reduced flask charges per use sets a maximum on the trade site's signed value. Damage ranges and unrolled jewel recipe affixes are searched by presence. In PoE2, the search also includes anoints, equipped augment effects, granted skills, and individual Mage’s Legacies. Gear with no declared affixes or augments searches by base and rarity, plus its name if unique.

In **Trade**, select an item slot and open **Market → League** to choose the league for that game. OverExile uses the current selection or your saved league if the picker is closed. If neither is available, it looks up the current softcore trade league on poe.ninja.

The Items guide starts with **Stash** collapsed. Select **Stash** to see spare gear. Longer lists expand to the available screen height. Use the mouse wheel over an item or drag the scrollbar to reach the remaining rows.

### Follow a route to a notable

Path guidance is available in [OverExile 0.7.6](releases/v0.7.6.md) and later.

1. Open a build in Solved Exile and select the guide stage you want to follow.
2. Open the passive tree in PoE1 or PoE2 (default **P**) and choose **Game tree**. Look for the guidance card below **Passives**, near the upper left.
3. Choose a priority and either **On build** or **Off build**. OverExile recommends a notable automatically. Start at the gold ring marked **1** and spend the point in game.

![PoE2 Ice Shot tree with the guidance card below Passives on the left and gold rings 1–5 on the lower-right branch.](screenshots/overexile-path-guidance.png)

#### Read the recommendation

In this Ice Shot example, **DPS** and **On build** are selected. The [guidance card](screenshots/overexile-path-card.png) recommends **Coming Calamity** with **6 points left**. The estimated **+15% DPS** applies to the whole six-point route, including travel nodes. **① Attribute** names the first passive to take.

Follow the [numbered gold rings](screenshots/overexile-path-steps.png) from **1** upward. OverExile marks up to five steps at once. As it sees you spend points, it updates the route and renumbers the next steps. In PoE2, **I** and **II** beside a notable identify its weapon set.

#### Choose what to improve

| Priority | How OverExile compares routes |
| --- | --- |
| **DPS** | Percentage increase in damage per remaining point. |
| **Defenses** | Percentage increase per point in effective health (EHP) for PoE2 or Life for PoE1. |
| **Best of both** (default) | Average of the two percentage changes per remaining point. A loss in one offsets a gain in the other. If only one is measurable, OverExile uses it. |

OverExile compares the shortest connected path to each eligible notable. The highest gain per point wins, with shorter paths winning ties. For example, **+15% DPS in six points** averages **2.5% per point**. A different route with **+9% in three points** would rank higher for DPS at **3% per point**.

#### Choose where to look

- **On build** (default) keeps the whole route inside the current guide stage.
- **Off build** looks for notables outside that stage within five points of your class start or a shared passive you’ve allocated. If none are that close, it compares the nearest alternatives. Routes can use shared travel nodes in the guide. They avoid weapon-set branches and unspent keystones.

Both modes skip ascendancy wheels and PoE1 cluster jewels. The switch changes recommendations only. Your saved build, PoE2’s in-game guide and off-build warnings stay the same. OverExile remembers your priority and switch position. Select **×** to pause guidance and choose any priority to resume.

While the passive tree is open, route comparisons use Solved Exile’s **Settings → Appearance → Performance mode**. Choose **Low Power** for one calculation at a time. **Balanced**, **Turbo** and **Overdrive** allow up to two, three and four at a time, depending on the device. Changes take effect on the next comparison.

Clicking around, searching or panning keeps the current comparison running. Spending or refunding a point that changes the available routes starts a new comparison. Changing the priority ranks the same results again immediately.

Closing the tree stops unfinished comparisons. Opening Items or Skills alone won’t start a comparison. OverExile keeps completed results for **On build** and **Off build** separately during a session. When you reopen the tree, it checks the character, guide, allocations and routes before reusing the results or starting a fresh comparison.

#### Resume your PoE2 tree

With [character tracking](#compare-your-poe2-character-with-a-guide) enabled, OverExile starts from the last-played character’s refreshed main tree. You can reopen the tree, pan to another area or switch guide stages without showing every spent point again. OverExile still checks the camera before drawing rings at the current zoom.

Clear visual readings update the route as you spend or refund points. An obscured node keeps its last known state. A refresh adds changes from the character API and preserves visual corrections where the API still reports the old state. Those corrections last for the current character and game window while OverExile is running.

After changing characters, use **Refresh now** in **Guidance**. If the last-played character or tree version cannot be verified, OverExile falls back to what it can see. Selecting a different character just for comparison won’t put that character’s points on your tree.

#### Understand the estimates

Solved Exile uses the guide’s skills, gear, jewels and settings with the guide passives OverExile knows you’ve spent. **Off build** also includes allocated shared passives outside the guide. The percentage covers the entire route. A jewel equipped only on your character can change how much you actually gain.

| What you see | What it means |
| --- | --- |
| **Aligning visible tree…** | OverExile is checking the current view so it can place the numbered rings. |
| **Comparing routes…** | Solved Exile is calculating gains. A counter shows progress when it checks routes individually. |
| **Up to** a number of points | Some allocations are still unknown. Pan across your spent passives and release the mouse to refresh the route. |
| **Nearest reachable notable** | **On build** can still show the shortest path to a guide notable when the calculator is unavailable or finds no measurable gain. |
| **No measured upgrade for this priority.** | **Off build** found no improvement for the selected priority. Try another priority to compare the same results. |
| **Could not compare this loadout.** | **Off build** leaves the tree unmarked when the calculation fails. Reopen the tree to retry. |
| **No reachable notables** | Check the selected stage and switch position. Bring your class start or a connected, allocated branch into view. |

### Actual allocation and Planning

**Actual allocation** leaves the game tree visible and click-through. Use the game's normal controls to pan, zoom, and allocate passives.

Open **Passives** to use **Game tree** in Classic, Workstation, or Nostalgia. In Workstation, the game shows through the active **Tree** tile. You can resize it and use the other docked panels alongside it. If you’ve closed that tile, choose **Add panel → Tree**. In Nostalgia, the switch is in the left sidebar and the tree controls are along the bottom. **Atlas** opens in the full planner.

Change the look, palette, or light and dark mode under **Settings → Appearance**. The Items and Skills guide buttons and their translucent frames follow the site colors automatically. Use **Settings → OverExile** to adjust panel opacity and passive highlight colors.

In PoE2, open **Passive Skills** and use the **Build Planner** button at the upper left. If **Active Build** shows a different guide or **None**, choose **OverExile**. PoE2 highlights the passives to take. Switching builds or stages in Solved Exile updates the same `OverExile.build` file, including weapon-set assignments. The in-game guide description shows the current build name. PoE2 watches this folder for changes. [GGG’s Build Planner guide](https://www.pathofexile.com/developer/docs/game#buildplanner)

PoE2 saves each character’s guide choice on exit. Leave OverExile running in the tray, or start it before the game. Once its guide exists, OverExile sets **Active Build** for the next launch if exactly one character has a saved guide entry. For a new character or a profile with several entries, launch OverExile with `--guide-character "CharacterName"`. This targets that character and preserves the others. The in-game picker applies a choice immediately during a session.

To show the remaining branches, enable **Settings → OverExile → Hide allocated passives in the PoE2 in-game guide**. This is off by default. OverExile checks the tree visible in the game, including when a saved build uses an older layout. For points spent on Weapon Set I or II, OverExile checks the node artwork and its connections on both Passive Skills and Refund Passives. Planned nodes can also have a colored outline. Each remaining branch keeps its first connection to the allocated tree. Between unfinished branches in the same weapon set, PoE2 draws the already-lit connections between spent nodes. The guide keeps the endpoints of any span whose connection OverExile has yet to confirm is lit. While the tree is open, OverExile checks a change to a previously seen allocation or connection on a second input before updating the guide. This keeps a momentary highlight from making the in-game planner flicker.

After a restart, OverExile can reuse a filtered guide when its local record matches the current build, stage and guide file. Otherwise the full route appears until the current character’s tree or a game capture provides allocation data. Changing stages or builds, or disabling the filter, updates the guide immediately. For an older build, a confirmed game layout supplies the connections and available passives. Solved Exile keeps the full tree.

| Default highlight | Meaning |
| --- | --- |
| PoE2 Build Planner highlight | The active build or stage calls for this passive. PoE2 chooses its color. |
| Cyan | Planned node or path that still needs allocation. OverExile draws it in PoE1, and in PoE2 when **Highlight planned passives in PoE2** is on or the native guide is unavailable. |
| Red | Verified allocation outside the selected build. |
| Soft cyan | Correctly allocated node or path when **Show allocated** is on. |
| No highlight | Matching or unverified allocation, by default. |
| Numbered gold ring | A suggested step toward a notable. Follow [path guidance](#follow-a-route-to-a-notable) from **1**. |
| Coral ring | Passive-tree search result. |

Hover a passive to see Solved Exile’s tooltip. By default it appears on allocated passives and on unallocated passives in your build. The game handles clicks as usual. If the game tooltip hides the allocation, OverExile can still show the Solved Exile card when your settings allow both allocation states for that passive. If OverExile cannot identify the passive or retrieve its card, you see the game tooltip.

Open **Settings → OverExile** or select the **OverExile** version button just to the right of **Save** or **Saved** in the desktop toolbar. The switch at the end of the group slides right for **Game tree** and left for **Planner**. Closing Settings returns you to the same planner tab or game tree. Use **Show allocated** to show or hide matching nodes and paths.

Choose which passives show Solved Exile tooltips using **Allocated in build**, **Unallocated outside build**, **Unallocated in build**, and **Allocated outside build**. Switch a category off to use the game tooltip for those nodes. OverExile saves these four settings separately for PoE1 and PoE2.

Enable **Settings → OverExile → Highlight planned passives in PoE2** to draw the remaining nodes and their connections alongside the in-game Build Planner. The switch defaults to off. The **Needs allocation** color applies to OverExile’s planned path in both games.

Expand your ascendancy wheel in **Game tree**. If your ascendancy matches the guide’s, OverExile leaves the card hidden even when you have allocated different points. If the ascendancies differ, the **Guide ascendancy** card shows the target ascendancy and planned path in the **Needs allocation** color. Clicks pass through the map to the game.

Some ascendancies, such as Lich and Abyssal Lich, share a layout. OverExile checks the last-played PoE2 character when a recent refresh is available. If the wheel could still match your guide, the card stays hidden. Normal highlights remain available on compatible passives.

Under **Highlight colors**, select a swatch to adjust its red, green, and blue values, or enter a six-digit hex color. **Incorrect allocation**, **Allocated**, and **Search matches** also apply to both games. Select **Reset colors** to restore the defaults.

Use Solved Exile's **Node power** button to display its real DPS, Defence, or Both effects. The dots, percentage labels, and marker rings appear on the game tree. Type into **Search nodes** to mark matching passives. When you collapse the right sidebar in PoE1, the search controls move to the right edge. In PoE2 they stay inset to leave room for the game's controls.

**Planner** opens the complete Solved Exile planner, including its interactive tree, Items, Skills, Config, Calcs, and dialogs. Planner clicks do not reach the game. OverExile uses the current game camera to align the planner when it can verify the geometry. Select **Game tree** to restore the click-through overlay. The game camera and allocations do not change during alignment.

Select **Tree** from another planner section to return to the game tree in Actual allocation mode. In Planning, Tree returns to the interactive planner.

### Other controls

- **Ctrl+K:** open Solved Exile's search palette. The shortcut is active only when the expanded overlay is ready and the game or overlay has focus. It does not reach the game. OverExile leaves shortcuts already owned by another application unchanged.
- **Panel opacity** includes a **Global opacity** slider and individual sliders for the side panels, toolbars, planner sections, guides, menus, tooltips, notifications, and footer. Each global step shifts every individual slider by one percentage point, within 0–100%. Lowering global opacity by 10 moves panels at 55% and 74% to 45% and 64%. At 0% the game shows through that panel. The passive tree in **Planner** always stays at 100% so it covers the in-game tree. Your profile saves each slider value. The **Game tree highlights and Node Power** slider dims OverExile’s drawings. PoE2 controls its native Build Planner path. Choose **Reset overlay opacity** in the system tray to restore all areas to 100%.
- **Show ascendancy card** is on by default. Turn it off under **Settings → OverExile** to hide the comparison card while keeping highlights on the game tree. OverExile remembers the choice for both games.
- **Report bug** opens the same form as the bug icon beside **Reload** in the top bar. You choose which details to include before submitting. [GitHub issue template](https://github.com/badhex/OverExile/issues/new?template=bug_report.md)

On KDE Wayland, the overlay follows the active game window. Other windows, desktop panels, and the system tray can appear in front of it.

## Saved builds and sign-in

Open **Builds → My builds** to switch between saved builds. When you open a Live build from the PTR, choose **Switch to 0.5 Live** to open the original or **Open copy in 1.0 PTR** to work in the test realm. For a slow account build, **Close My builds** returns to the planner. If a build fails to open, the message beside its name stays visible. Choose **Retry** to open it again, **Versions** to check its history, or **Import** if you have the original code or file.

### Choose your next PoE2 upgrade

Open a guide, select your target loadout in the build toolbar, then choose **Guidance** beside **Notes** on the right. If the sidebar is closed, open the Inspector first. The panel shows the character, refresh time, build and loadout used for the comparison. After switching characters, use **Refresh now**. [Connect or choose a character](#compare-your-poe2-character-with-a-guide) if the panel is waiting for one.

The highlighted **Next upgrade** is the largest measured improvement for your priority.

![Ice Shot with Best of both selected. Cultist Bow leads at +60.89% DPS. Plate Belt adds 11.13% EHP.](screenshots/overexile-guidance.png)

| Priority | How Guidance ranks changes |
| --- | --- |
| **DPS** | Percentage increase in damage for the guide’s main skill on your character |
| **Defenses** | Percentage increase in effective hit points (EHP) |
| **Best of both** | Average of the two percentage changes, including any loss in either stat |

Solved Exile calculates each change separately on a copy of your character at its current level. Guidance checks the next reachable guide passives, a single gem level, individual support changes and equipment from the target loadout. For example, you can compare a bow swap with a support gem and see how each affects both damage and EHP. Each estimate assumes the same starting equipment and skills, so refresh after making changes. The list follows the loadout selector automatically.

Only positive results for the chosen priority lead the list. Expand **Other guide changes** to review tradeoffs, missing skills, unmet requirements and changes without a measurable gain. If the guide skill is missing or ambiguous, use **Defenses** until the skill is available. These comparisons do not account for trade prices.

Select **Done** after an upgrade or **Dismiss** to keep a preferred item or skill. **Done or dismissed → Restore** brings a suggestion back. Progress for saved builds stays on this device, separately for each character, build and loadout. The diagonal arrows beside **Refresh now** open the list in **Full screen**. Press **Escape** or select **×** to return to the sidebar. Guidance never spends points or changes your build.

### Compare your PoE2 character with a guide

In the overlay, open **Builds → Import** and connect the Path of Exile account you play on. After authorization, OverExile reads the active character and saves a separate build under that character’s name in **Builds → My builds → This device**, in the overlay’s browser profile. You can switch guides and loadouts while comparing the same character. If you edit a saved character snapshot, OverExile preserves your copy.

In the left **Skill DPS** panel, the shaded **Current** column shows your character’s displayed value minus the guide’s displayed value. It follows the sidebar’s theme and opacity. A green plus means the character’s number is higher and a red minus means it is lower. Equal values and rows without a matching stat stay blank. Percentages show the difference in percentage points.

Use the split-panel icon at the top right of **Skill DPS** to collapse or expand **Current**. The matching icon in Solved Exile’s toolbar hides the entire left panel. When you reopen it, OverExile remembers your column preference.

Hover or keyboard-focus a **Current** cell to see your character’s actual value and the calculation steps and sources available in Solved Exile. Equal values have a blank cell you can still inspect. Click the cell or press **Enter** to keep its tooltip open. **Escape** dismisses it.

Solved Exile calculates both DPS values for the selected skill, damage mode and weapon set. Each build supplies its own gem levels, supports, gear and configuration. Choosing another skill set in the guide can change the comparison. The in-game tooltip can also differ from Solved Exile’s estimate.

**Settings → OverExile → Current character** contains the tracking switch, the refresh interval and **Refresh now**. Tracking starts enabled and checks every 15 minutes while PoE2 is open. The refresh control reports account connection and rate-limit messages.

Background checks reuse your last calculation when the character’s build is unchanged. Gaining experience alone won’t restart it. A new character or a change to your level, equipment, jewels, skills or allocated points triggers a refresh using one calculator.

After switching characters in PoE2, select **Refresh now**. If the account still shows the previous character, choose the new one from the list under **Track active PoE2 character**. This immediately refreshes the comparison and leaves the open build alone. OverExile returns to **Automatic (last played)** when the account reports a switch or the session ends. You can also select **Automatic (last played)** yourself.

### Import builds

The first launch can import builds saved in Firefox’s older local storage. Use the browser export companion below for device builds stored in IndexedDB. Each game has its own library. OverExile also remembers the last selected PoE2 realm.

To open a planner build file, select **Upload file** in the planner’s import panel (**File** in older layouts). Choose the file to import it, or cancel to return to the same panel.

To import a public guide, open **Builds → Import**. Choose **Import a guide** with the **OE** icon beside **Upload file**. In the older import layout, expand **Import a guide** below **Paste a build**. The **?** lists supported sites and link types. Mobalytics profile links can end in a guide name or a document ID.

Paste the URL and select **Load guide**. Select **Import full guide as one build** to keep all published stages together, or choose a **Build variant** and select **Import selected variant**. Both actions open a new build. Use Solved Exile’s **Save** to keep it. Switch stages with the build’s loadout selector. The build’s **Notes** include guide-wide advice and notes labeled by stage.

A full PoE2 guide can include both the author’s Path of Building export and the stages published on Mobalytics. When a published stage uses a newer passive tree, OverExile hides its older **Author —** counterpart in the quick menus. Open **Manage loadouts** to see both versions. This also works for previously saved guides and leaves equipment, skills, configuration and Notes intact.

For a single PoB share or exported build file you can use Solved Exile’s **Paste code or link** or **Upload file** option. Use **Import a guide** to combine stages or track future guide updates.

For PoE2, the importer accepts Mobalytics, Maxroll, PoE2 Vault, PoE Vault, PoEBuilds.cc and RaidDex guides, plus pobb.in and poe.ninja build shares. On PoE Vault and PoEBuilds.cc, choose a guide page that links a supported build or planner. For a PoE Vault article with only an embedded planner, open its planner and choose **Export .build**, then select **Paste a build → File → Open guide build** in Solved Exile. PoE2 Vault’s suggested passive names appear in Notes when the author has only published recommendations.

For PoE1, use a public pobb.in or poe.ninja PoB share, or a supported PoE Vault or PoEBuilds.cc guide that links a PoE1 export. A full guide keeps the stages, equipment sets, skill groups and notes supplied by its author.

When a guide leaves the base type of a unique item ambiguous, the importer keeps its slot, name, and modifiers in the build’s Notes.

For Chrome, Chromium, Edge, Opera, or a different Firefox profile, use the [browser export companion](../browser-import/README.md):

1. Load the companion in the browser profile that contains your builds.
2. Open the matching PoE1 or PoE2 planner in Solved Exile. Select **Prepare build export**, then **Save build file**.
3. Save your work in OverExile and quit it.
4. Start OverExile with `--import-builds FILE`, where `FILE` is the exported JSON file.

The companion reads only the local saved-build library and matching active selection, with user-triggered active-tab permission. It does not copy sign-in information or unrelated browser data. The export contains saved build codes, not account data or unsaved drafts.

OverExile merges builds by ID and saved timestamp. It keeps more recent saved copies and the current selection. The live planner recalculates the imported builds.

### Track a guide for updates

OverExile reads the first line of the build’s **Notes**. A supported guide URL alone on that line turns on tracking. Importing a guide puts its URL there automatically. Save the build in Solved Exile to keep the link with its device copy, cloud save, or exported build. Full-guide imports follow all loadouts. Single-variant imports follow the selected variant in the profile that imported it.

To link an existing build, select **Track guide** beside **+ New** on the planner bar. This opens **Settings → OverExile → Build guide updates**. Enter a supported guide URL and select **Track guide**. The link is saved above your existing Notes. Select **Apply guide** to load the source into that build for the first time. These settings also let you replace the link, stop tracking, or check immediately. You can also paste the URL on the first line of Notes and save. When a profile sees a link for the first time this way, it checks the current source and watches for changes from that version, using the full guide when available.

While OverExile is running, it checks linked guides every **15 minutes** by default. Change **Check every (minutes)** in the same settings. When the importable build data or notes change at the tracked URL, **Update guide** appears beside **+ New** for that build. The settings show when OverExile found the change and when it last checked. If the author publishes a new URL, use **Replace guide**.

To check an update first, open **Settings → OverExile → Build guide updates** and select **View changes**. This leaves the open build alone. OverExile compares the publisher's versions for the full guide or the variant you follow. The summary lists changed stages, passive counts, skill links, equipment slots and Notes. An older subscription may lack a detailed comparison until OverExile sees the same publisher version again or you apply an update.

Select **Update guide** once to update immediately. OverExile saves a recovery copy, then replaces the guide in the same library entry. Solved Exile can refresh an automatically generated name when the main skill changes. Custom names stay in place. OverExile imports the publisher’s latest Notes and restores the guide URL on the first line so checks continue. **Last update** in settings describes the version you actually received, even if the publisher changed it after your preview.

For cloud builds, OverExile uses your signed-in Solved Exile session to check the saved version before **Apply guide**, **Update guide** or **Undo last update**. If the saved copy is unavailable or has changed, OverExile stops before saving over it. Check your connection, keep a separate copy of any unsaved edits, then reopen the latest build from **My builds** and try again.

If you have unsaved edits, Solved Exile pauses the update. Choose **Cancel** to keep editing or **Discard** to replace those edits with the new guide. **Save, then load** saves your edits before the update replaces the same entry. To keep both versions, cancel and save a separate copy first.

Select **Undo last update** in the success notice or in **Build guide updates** to restore the last saved build, including your own Notes and loadouts. **Discard** leaves discarded edits out of the backup. **Save, then load** includes the edits. The publisher's update remains available after Undo. You can also undo the first **Apply guide** on a manually linked build.

Each tracked build keeps one restore point in this OverExile profile, including across restarts. The next successful update replaces it. Undo refuses to overwrite later edits. Stopping tracking, changing the link or clearing the profile removes access to this history.

### Paste a build or sign in

In Solved Exile, open Import and select **Paste a build**. Use Ctrl+V or Command+V in the focused input field. OverExile does not read the clipboard.

Select **Sign in** in Solved Exile settings to open the provider page in a separate native browser window. The overlay releases input until sign-in returns or you close the window. Some identity providers refuse embedded browsers. If that occurs, use another supported sign-in provider.

On KDE, **Cancel sign-in** returns to the open planner. If the planner asks to reload after sign-in, choose **Stay** to keep editing the current draft or **Leave** to reload with the linked account.

The planner and sign-in window use the same isolated site profile. OverExile does not copy credentials, authorization codes, cookies, or session tokens from other browsers. The Firefox importer uses a read-only copy of the origin-specific database. The Qt and Wry engines keep separate local stores.

## Tray controls and updates

The tray icon remains available when the game or tree is closed. On macOS it appears in the menu bar. On Linux, the tray requires a StatusNotifierItem-compatible host, such as KDE Plasma. If no tray is available, the overlay settings still work.

| Tray control | Action |
| --- | --- |
| Show / resume | Restore a collapsed or paused overlay. Normal tree visibility checks still apply. |
| Pause overlay | Hide the panels and highlights until you resume them, even if you reopen the tree or install an update. |
| Check for updates | Check the Flatpak update source or GitHub Releases for your installation. |
| Automatic updates | Enable or disable automatic checks and restarts. OverExile saves this setting. |
| Install update and restart | Install the verified downloaded release. Unavailable during sign-in. |
| Open release page | Open GitHub Releases. |
| Quit OverExile | Close the companion. |

### Automatic installation

Version 0.2.0 is the first updater-enabled release. Upgrade older archives without an updater manually. Install complete new archives in separate writable folders.

Managed installations check for newer stable releases at startup and every six hours by default. The updater verifies `SHA256SUMS` and GitHub's asset digest when available. It does not need a GitHub access token.

The **↻ Reload OverExile** button sits beside the OverExile version. When a verified update is ready, the button shows an update indicator. Its tooltip names the new version. Select it to install that version and reopen your planner with the same profile. A regular Reload reopens the current installation. In a Flatpak it also picks up updates already installed by the desktop software manager. If the planner asks about unsaved edits, **Stay** keeps your work open and the update ready. **Leave** continues the restart.

Automatic restarts wait until the overlay is idle and the planner has finished saving. You can also install a ready update from the tray. The standalone planner waits for you to request a restart.

The updater replaces the complete release and waits for the new controller to confirm startup. If startup fails, it restores the previous release. If the replacement remains running without confirmation, it keeps both releases and reports the unconfirmed result. Saved builds and browser profiles stay outside the installation folder.

Your existing shortcut to the updated installation opens the new version. Starting with 0.4.0, a copy launched from another folder also opens the newest compatible installation that OverExile has verified and successfully started for your OS account. It keeps your shortcut’s profile, working directory, and launch options. If you remove that installation or change its files, OverExile looks for the next verified version.

A separate copy built before this feature, including an early 0.4.0 development build, needs one in-place update to gain this behavior. Use `--version` to check the version of a particular executable.

Development builds, incomplete or modified installations, and Wine installations without Windows access-control lists require manual updates. Use **Open release page** to download the archive. An unavailable GitHub repository does not prevent startup.

Checksum checks verify release integrity, not publisher signing or notarization. The updater does not request administrator access or disable OS security checks.

## Troubleshooting and current limits

- **No passive highlights:** OverExile follows the tree revision in the current Solved Exile calculation, including unsaved conversions. OverExile starts with the PoE2 1.0.1 tree (revision 100) for both Live and PTR. It also supports unconverted PoE2 0.5.5 builds (revision 5) and PoE1 3.30 (revision 330). It downloads each public tree on first use. PoE1 passives created by equipped cluster jewels have no fixed position in the public base tree.
- **Missing or uncertain allocations:** comparison covers playable main-tree nodes, recognized expanded ascendancy wheels, and official replacement positions. Obscured or ambiguous nodes remain unknown unless recent verified evidence is available. Independent jewel allocations can use visible node-frame evidence. A matching position across ascendancies does not prove equal bonuses.
- **Alignment after pan or zoom:** large camera changes can require a new registration. OverExile clears marks when it cannot verify their position. If it starts at an extreme zoom, zoom out once to establish alignment.
- **Tooltips and side windows:** the detector excludes native tooltips from allocation evidence. The overlay clips paths and highlights at tooltip and HUD boundaries. If tooltip bounds are uncertain, only the native highlights pause. The planner stays visible.
- **Node power:** OverExile projects the site's calculated effect. It does not calculate separate scores. If the renderer or geometry cannot be verified, the effect is omitted.
- **Search:** Actual allocation uses the site's visible result IDs or public node names and stats. Result counts can differ from the site's search engine. Planning uses the real site results.
- **Mode switching:** if camera alignment fails, the planner opens after a short timeout. OverExile does not automate game allocations or camera movement.
- **Platform support:** Windows and macOS require native validation of mixed-DPI positioning, focus, screen lock, and click-through timing.

## Command-line options

Use `./overexile --help` on Linux, `overexile.exe --help` on Windows, or the executable inside the macOS app bundle. In a Linux source checkout, use `./scripts/run.sh` instead.

| Option | Purpose |
| --- | --- |
| `--inspect` | Show target window, import, graph, and guide-path status without opening a browser or writing a guide. |
| `--reimport` | Refresh saved Firefox builds. |
| `--import-builds FILE` | Merge a browser-companion export once. |
| `--firefox-profile PATH` | Select a Firefox profile. |
| `--build-planner PATH` | Override the PoE2 BuildPlanner directory. |
| `--guide-character NAME` | Select OverExile as this character’s saved native guide. Useful for a new character or multiple saved characters. |
| `--poe1-tree-data PATH` | Use a local copy of the pinned PoE1 passive tree. |
| `--tree-data PATH` | Use a local copy of either supported PoE2 tree. Other revisions are cached when needed. |
| `--no-native-guide` | Use OverExile’s highlights for planned PoE2 passives and skip native guide updates. |
| `--planner-only` | Open the full planner in a regular window. |
| `--focus-only` | Hide the overlay when neither the game nor the overlay has focus. |
| `--safe` | Accepted for compatibility. Every launch uses input-triggered capture. A key or mouse-button release or vertical wheel turn in the game or overlay authorizes one read of the game window for Passives, Items, and Skills. The first reveal requires the native title text in that capture. Panel openings allow 650 ms for the game to draw, including time spent holding the passive-tree shortcut. Pixel-based node highlights follow camera verification. During a tree drag, colored marks hide and redraw shortly after mouse-up. Moving the pointer anywhere along the top, bottom, left, or right edge of the game window hides the path and Node Power while the planner panels stay visible. After moving back inside, the next key release, mouse-button release, or vertical wheel turn refreshes the marks. A burst of wheel turns redraws once when zoom settles. Hovering and idle time take no screenshots. |
| `--backend qt` / `--backend gtk` | Select the Linux KDE or GTK backend. |
| `--planner-realm live\|ptr` | Override the last opened planner realm. |
| `--no-auto-update` | Disable automatic checks and restarts for this run. Manual checks remain available. |
| `--start-paused` | Start hidden until you resume from the tray. |
| `--version` | Print the application version. |

On macOS, detecting in-game releases and wheel turns requires Input Monitoring permission for OverExile.

The bug button opens an editable GitHub draft. It includes OverExile’s version, the available Solved Exile version identifiers, platform, rendering backend, game and realm, overlay mode, and planner viewport. When the site shows separate loaded and published versions, the report labels each one. Add the game patch and steps to reproduce before submitting. You choose which screenshots or logs to attach.
