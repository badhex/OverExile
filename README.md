<h1 align="center">
  <img src="assets/overexile-banner.svg" alt="OverExile — Live build guidance for Path of Exile" width="1000">
</h1>

<p align="center">
  <a href="https://buymeacoffee.com/yw8bg7mau">
    <img src="assets/buy-me-a-coffee.png" alt="Buy me a coffee" width="200">
  </a>
</p>

OverExile brings the live [Solved Exile planner](https://app.solvedexile.com/) into Path of Exile. See build calculations, notes, and passive-tree guidance alongside the game.

**Game support:** Path of Exile 2 today. Path of Exile 1 support is planned.

**[Download](https://github.com/badhex/OverExile/releases)** · [User guide](docs/user-guide.md) · [Report a bug](https://github.com/badhex/OverExile/issues/new?template=bug_report.md)

## In action

![Live PoE2 passive tree with OverExile build paths, calculations, and DPS Node power highlights](assets/overexile-live-node-power.png)

*Live PoE2 overlay with cyan planned paths and DPS Node power highlights.*

## Features

- **Live planner:** Solved Exile's calculations, build selector, inspector, history, notes, items, and skills.
- Compare gear and skill gems alongside your build. Open PoE2’s Inventory or Skills panel and use its guide toggle. Click through empty space to keep playing.
- **Actual allocation:** click-through guidance on the in-game passive tree. Cyan marks missing allocations; red marks incorrect allocations.
- **Planning:** edit builds in the complete Solved Exile planner. Switch back to Actual allocation without moving the game camera.
- **Tree tracking:** automatic pan and zoom alignment, Node power for DPS, Defence, and Both, plus node search highlights.
- Import a public PoE2 guide as one build with switchable loadouts, or import one variant. You can also import saved builds from Firefox, Chrome, Chromium, Edge, and Opera.
- **Desktop integration:** tray controls and verified automatic updates.

OverExile uses rendered game pixels and public tree data. It does not read game memory, inject code into the game, or automate gameplay.

## Download and setup

Get the available archives from [GitHub Releases](https://github.com/badhex/OverExile/releases).

| Platform | Start OverExile |
| --- | --- |
| Linux x86-64 | Extract the archive and run `./overexile`. |
| Windows x64 | Extract the ZIP and run `overexile.exe`. |
| macOS (Apple Silicon or Intel) | Open `OverExile.app` when a native archive is available. |

Linux is the primary tested platform. Windows and macOS support is experimental. The Releases page lists the builds available for each version.

1. Verify the archive against `SHA256SUMS`.
2. Extract the complete archive into its own writable folder. Keep the bundled files together.
3. Follow `RUNTIME.md` to install the required runtime packages.
4. Start the game in windowed or borderless mode. Launch OverExile.
5. Open the passive tree and select your build in Solved Exile.
6. Use **Planner** or **Game tree** beside **OverExile** to switch views. Select **OverExile** to open its section in **Config**.

The tray menu can pause or resume the overlay and install verified updates. Save your build before you request a manual restart.

## Documentation

- [User guide](docs/user-guide.md) — installation, controls, updates, and troubleshooting.
- [Browser build import](browser-import/README.md) — import your saved builds from any supported browser.
- [Development guide](docs/development.md) — build from source, architecture, tests, and release maintenance.

## Support

Report a problem through [GitHub Issues](https://github.com/badhex/OverExile/issues) or select **Report bug** in OverExile settings. The app opens the issue template in your browser without uploading logs or saved builds.

## License

[MIT License](LICENSE). OverExile is an independent companion, not affiliated with Grinding Gear Games or Solved Exile.
