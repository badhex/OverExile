#!/usr/bin/env python3
"""Package only the built native executables and public release documents."""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from release_assets import PLATFORMS, archive_name, expected_assets, flatpak_name

ROOT = Path(__file__).resolve().parents[1]
FLATPAK_ID = "io.github.badhex.OverExile"
FLATPAK_RUNTIME_BRANCH = "51"
VERSION = re.compile(r"v?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z")
WEBVIEW2_LOADER_SHA256 = "86545b66cdb0603bc26b626fb9ad610cb6e71f28d468f5ea66df23b03dda96d5"
MARKER = re.compile(r"\[release (v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))\]")
RELEASE_MANIFEST = "overexile-release.json"
MAC_SIGNATURE = "Contents/_CodeSignature/CodeResources"


def release_version(requested: str) -> tuple[str, str]:
    match = VERSION.fullmatch(requested)
    if match is None:
        raise ValueError("Release version must be vMAJOR.MINOR.PATCH (for example v0.1.0).")
    version = ".".join(match.groups())
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    if version != manifest["package"]["version"]:
        raise ValueError(f"Release version {version} does not match Cargo.toml {manifest['package']['version']}.")
    return version, "v" + version


def requested_version(requested: str, event: Path | None) -> str:
    if requested:
        return requested
    if event is None:
        raise ValueError("Supply a release version or a GitHub event file.")
    payload = json.loads(event.read_text(encoding="utf-8"))
    message = (payload.get("head_commit") or {}).get("message", "")
    matches = MARKER.findall(message)
    if len(matches) != 1:
        raise ValueError("The main-branch commit must have exactly one [release vMAJOR.MINOR.PATCH] marker.")
    return matches[0]


def expect_binary(path: Path, platform: str) -> None:
    if not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"Missing executable: {path}")
    # Inspect the native architecture directly; don't accidentally archive a
    # cross-compiled binary, a shell script, or an executable for another OS.
    with path.open("rb") as stream:
        head = stream.read(64)
        if platform == "linux-x86_64":
            valid = len(head) >= 20 and head[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", head, 18)[0] == 62
        elif platform == "windows-x86_64":
            valid = False
            if len(head) >= 64 and head[:2] == b"MZ":
                offset = struct.unpack_from("<I", head, 60)[0]
                if offset <= path.stat().st_size - 6:
                    stream.seek(offset)
                    pe = stream.read(6)
                    valid = pe[:4] == b"PE\0\0" and struct.unpack_from("<H", pe, 4)[0] == 0x8664
        else:
            cpu = 0x0100000C if platform == "macos-arm64" else 0x01000007
            valid = len(head) >= 8 and head[:4] == b"\xcf\xfa\xed\xfe" and struct.unpack_from("<I", head, 4)[0] == cpu
    if not valid:
        raise ValueError(f"{path} is not a native {platform} executable.")


LINUX_RUNTIME = """# Run OverExile on Linux

This archive targets x86-64 Ubuntu 26.04 LTS or a compatible newer Linux
distribution. It uses your distribution's GTK/WebKitGTK and Qt/KDE runtime
libraries; it does not contain system libraries or require a Rust compiler.

On Ubuntu 26.04, install these runtime packages from the official repositories:

```sh
sudo apt update
sudo apt install libgtk-3-0t64 libwebkit2gtk-4.1-0 \\
  layer-shell-qt liblayershellqtinterface6 libkf6globalaccel6 \\
  qt6-wayland qt6-qpa-plugins qml6-module-qtquick \\
  qml6-module-qtquick-window qml6-module-qtqml-workerscript \\
  qml6-module-qtquick-controls qml6-module-qtquick-dialogs qml6-module-qtquick-templates \\
  qml6-module-qtwebengine qml6-module-qtwebchannel \\
  curl libglib2.0-bin xdg-utils
```

Keep the extracted folder intact, including `overexile-updater`,
`overexile-kde-host` and `overexile-release.json`. From the extracted folder,
run:

```sh
./overexile
```

Use a normal windowed or borderless Path of Exile 1 or 2 window. KDE Wayland uses the native
layer-shell helper. X11 uses the GTK/WebKitGTK adapter. Native Wayland game
capture is not yet supported. See README.md for controls and current limits.
"""
WINDOWS_RUNTIME = """# Run OverExile on Windows

This is the portable x86-64 Windows build. Extract the entire ZIP, then
double-click `overexile.exe` to start OverExile in the system tray.

- Keep the extracted folder intact, including `overexile-updater.exe` and `overexile-release.json`.
- Keep the included `WebView2Loader.dll` next to `overexile.exe`. The loader is from Microsoft's WebView2 SDK 1.0.3800.47; its redistribution license and notices are included.
- Install the official Microsoft Edge [WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) if it is missing.
- If a Microsoft C++ runtime DLL is missing, install the official [x64 Visual C++ Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist).
- Windows' bundled `curl.exe` is used for the verified first-run public tree download.
- Use a windowed or borderless Path of Exile 1 or 2 window. The Windows runtime adapter is experimental; Linux testing does not establish Windows game compatibility.

The executable is not signed with an Authenticode publisher certificate. Verify
its release checksum and use your normal Windows security controls.
"""
MAC_RUNTIME = """# Run OverExile on macOS

This archive contains a native {architecture} application bundle for macOS 15
or newer. Extract the ZIP and open `OverExile.app`. You can also run its
executable from a terminal to use command-line options:

```sh
./OverExile.app/Contents/MacOS/overexile --help
```

The app uses the system WKWebView and screen-recording APIs. Grant OverExile
Screen & System Audio Recording permission in System Settings > Privacy &
Security when macOS requests it; restart the application if macOS asks. Use
a windowed or borderless Path of Exile 1 or 2 window.

Do not modify files inside the app bundle. It contains the signed updater
helper and release inventory used for whole-bundle updates.

The application is ad hoc signed, **not notarized** and not signed with an
Apple Developer ID certificate. macOS may block a quarantined download. Verify
its release checksum and use the normal Privacy & Security approval process
only if you trust the release. Do not disable Gatekeeper globally.

The macOS runtime adapter is experimental; native compilation and unit tests
are not a substitute for testing gameplay on a real Mac.
"""


def copy_public_documents(stage: Path) -> None:
    for name in ("README.md", "LICENSE", "docs/user-guide.md", "docs/development.md"):
        source = ROOT / name
        if not source.is_file() or source.is_symlink():
            raise ValueError(f"Missing public release document: {source}")
        destination = stage / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
        destination.chmod(0o644)
    # Keep README images available offline without copying other app assets
    # or private screenshots from the working tree.
    branding = stage / "assets"
    branding.mkdir()
    for name in ("README.md", "overexile-icon.svg", "overexile-banner.svg",
                 "buy-me-a-coffee.png", "overexile-live-node-power.png"):
        source = ROOT / "assets" / name
        if not source.is_file() or source.is_symlink():
            raise ValueError(f"Missing public branding asset: {name}")
        shutil.copyfile(source, branding / name)
        (branding / name).chmod(0o644)


def copy_browser_companion(stage: Path) -> None:
    # Explicit public source list: never package exported build files,
    # browser profiles, private test data or extension signing keys.
    folder = stage / "browser-import"
    folder.mkdir()
    for name in ("manifest.json", "device-library.js", "collect.js", "popup.html", "popup.css", "popup.js", "README.md"):
        source = ROOT / "browser-import" / name
        if not source.is_file() or source.is_symlink():
            raise ValueError(f"Missing public browser companion file: {name}")
        shutil.copyfile(source, folder / name)
        (folder / name).chmod(0o644)


def manifest_path(platform: str) -> str:
    return f"Contents/Resources/{RELEASE_MANIFEST}" if platform.startswith("macos-") else RELEASE_MANIFEST


def file_inventory(root: Path, platform: str) -> list[str]:
    files = []
    marker = manifest_path(platform)
    for path in root.rglob("*"):
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ValueError(f"Non-regular entry in release inventory: {path}")
        relative = path.relative_to(root).as_posix()
        if path.is_file() and relative != marker:
            files.append(relative)
    return sorted(files)


def write_release_manifest(root: Path, version: str, platform: str) -> dict:
    files = file_inventory(root, platform)
    if platform.startswith("macos-"):
        # The bundle's resource seal includes this manifest. Describe the
        # expected signature file now, then verify the final inventory after
        # signing, without making any changes to signed resources.
        files.append(MAC_SIGNATURE)
    manifest = {
        "schema": 1, "version": version, "platform": platform, "files": sorted(files),
    }
    destination = root / manifest_path(platform)
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    destination.chmod(0o644)
    return manifest


def verify_release_manifest(root: Path, manifest: dict) -> None:
    platform = manifest["platform"]
    marker = root / manifest_path(platform)
    if (file_inventory(root, platform) != manifest["files"]
            or not marker.is_file()
            or json.loads(marker.read_text(encoding="utf-8")) != manifest):
        raise ValueError(f"Final release inventory does not match {marker}")


def write_app(stage: Path, binary: Path, updater: Path, version: str, arch: str) -> Path:
    if sys.platform != "darwin":
        raise ValueError("macOS bundles must be packaged and signed on a native macOS runner.")
    app = stage / "OverExile.app"
    contents = app / "Contents"
    executable = contents / "MacOS" / "overexile"
    executable.parent.mkdir(parents=True)
    shutil.copyfile(binary, executable)
    executable.chmod(0o755)
    worker = executable.with_name("overexile-updater")
    shutil.copyfile(updater, worker)
    worker.chmod(0o755)
    plist = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleDisplayName": "OverExile",
        "CFBundleExecutable": "overexile",
        "CFBundleIdentifier": "dev.overexile.OverExile",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "OverExile",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": "15.0",
        "NSHighResolutionCapable": True,
    }
    with (contents / "Info.plist").open("wb") as stream:
        plistlib.dump(plist, stream, sort_keys=True)
    subprocess.run(["plutil", "-lint", str(contents / "Info.plist")], check=True)
    for native in (executable, worker):
        architectures = subprocess.check_output(["lipo", "-archs", str(native)], text=True).split()
        if architectures != [arch]:
            raise ValueError(f"Unexpected Mach-O architectures for {native.name}: {architectures}")
    return executable


def verify_version(executable: Path, name: str, version: str, cwd: Path) -> None:
    actual = subprocess.check_output([str(executable), "--version"], cwd=cwd, text=True, timeout=30).strip()
    if actual != f"{name} {version}":
        raise ValueError(f"Unexpected {name} version: {actual!r}; expected {name} {version}")


def package(args: argparse.Namespace) -> None:
    version, tag = release_version(args.version)
    platform = args.platform
    binary = args.binary.resolve(strict=True)
    expect_binary(binary, platform)
    updater_name = "overexile-updater.exe" if platform.startswith("windows-") else "overexile-updater"
    updater = (args.updater or binary.with_name(updater_name)).resolve()
    expect_binary(updater, platform)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    destination = output / archive_name(tag, platform)
    if destination.exists():
        raise ValueError(f"Refusing to overwrite existing archive {destination}")
    if platform.startswith("linux-"):
        if args.kde_helper is None:
            raise ValueError("The Linux release must include the KDE native helper.")
        helper = args.kde_helper.resolve(strict=True)
        expect_binary(helper, platform)
    elif args.kde_helper is not None:
        raise ValueError("The KDE helper is only available for Linux releases.")
    with tempfile.TemporaryDirectory(prefix="overexile-package-") as temporary:
        stage = Path(temporary) / f"overexile-{tag}-{platform}"
        stage.mkdir()
        copy_public_documents(stage)
        copy_browser_companion(stage)
        if platform.startswith("linux-"):
            executable = stage / "overexile"
            shutil.copyfile(binary, executable)
            shutil.copyfile(helper, stage / "overexile-kde-host")
            executable.chmod(0o755)
            (stage / "overexile-kde-host").chmod(0o755)
            runtime = LINUX_RUNTIME
            if args.linux_baseline == "26.10":
                runtime = runtime.replace("26.04 LTS or a compatible newer Linux", "26.10 (local fallback; 26.04 compatibility unverified) or a compatible newer Linux").replace("On Ubuntu 26.04,", "On Ubuntu 26.10,")
        elif platform.startswith("windows-"):
            executable = stage / "overexile.exe"
            shutil.copyfile(binary, executable)
            build = binary.parent / "build"
            # Cargo now also groups build output by package name, then hash.
            # Search both layouts, restricted to the x64 SDK loader.
            candidates = [args.webview2_loader] if args.webview2_loader else sorted(
                [*build.glob("webview2-com-sys-*/out/x64/WebView2Loader.dll"),
                 *build.glob("webview2-com-sys/*/out/x64/WebView2Loader.dll")])
            if not candidates:
                raise ValueError("Missing x64 WebView2Loader.dll in the Cargo build output.")
            for candidate in candidates:
                expect_binary(candidate, platform)
                if digest(candidate) != WEBVIEW2_LOADER_SHA256:
                    raise ValueError("WebView2Loader.dll differs from the licensed SDK 1.0.3800.47. Update the pinned notice and digest with the dependency.")
            shutil.copyfile(candidates[0], stage / "WebView2Loader.dll")
            for notice in ("WebView2-LICENSE.txt", "WebView2-NOTICE.txt"):
                shutil.copyfile(ROOT / "scripts" / "licenses" / notice, stage / notice)
            runtime = WINDOWS_RUNTIME
        else:
            architecture = platform.removeprefix("macos-")
            executable = write_app(stage, binary, updater, version, architecture)
            runtime = MAC_RUNTIME.format(architecture="Apple Silicon (arm64)" if architecture == "arm64" else "Intel (x86-64)")
        worker = executable.with_name(updater_name)
        managed_root = stage / "OverExile.app" if platform.startswith("macos-") else stage
        if not platform.startswith("macos-"):
            shutil.copyfile(updater, worker)
            worker.chmod(0o755)
        if args.skip_smoke_test:
            if not platform.startswith("windows-") or sys.platform == "win32":
                raise ValueError("Skipping the smoke test is allowed only for an explicitly packaged Windows cross-build.")
            runtime += "\nThis fallback was cross-built and has not been run on a native Windows runner.\n"
        (stage / "RUNTIME.md").write_text(runtime, encoding="utf-8")
        manifest = write_release_manifest(managed_root, version, platform)
        if platform.startswith("macos-"):
            for signing_target in (worker, managed_root):
                subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(signing_target)], check=True)
        # This only exercises the early command-line parser; it does not
        # open the game, load the website, import profiles, or read captures.
        if not args.skip_smoke_test:
            subprocess.run([str(executable), "--help"], cwd=stage, check=True, timeout=30)
            verify_version(executable, "OverExile", version, stage)
            verify_version(worker, "OverExile updater", version, stage)
        verify_release_manifest(managed_root, manifest)
        if platform.startswith("macos-"):
            subprocess.run(["codesign", "--verify", "--strict", "--verbose=2", str(worker)], check=True)
            subprocess.run(["codesign", "--verify", "--deep", "--strict", "--verbose=2", str(managed_root)], check=True)
        # Write into a temporary path beside the intended archive so a
        # failed archiving operation cannot leave a partial release asset.
        with tempfile.TemporaryDirectory(prefix=".package-", dir=output) as archive_tmp:
            temporary_archive = Path(archive_tmp) / destination.name
            if platform.startswith("linux-"):
                with tarfile.open(temporary_archive, "w:gz", format=tarfile.USTAR_FORMAT) as archive:
                    archive.add(stage, arcname=stage.name)
            elif platform.startswith("macos-"):
                subprocess.run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", str(stage), str(temporary_archive)], check=True)
            else:
                with zipfile.ZipFile(temporary_archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
                    for file in sorted(stage.rglob("*")):
                        if file.is_file():
                            archive.write(file, arcname=file.relative_to(stage.parent).as_posix())
            temporary_archive.rename(destination)
    print(f"Packaged {destination} ({destination.stat().st_size:,} bytes)")


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def package_flatpak(args: argparse.Namespace) -> None:
    version, tag = release_version(args.version)
    binary = args.binary.resolve(strict=True)
    expect_binary(binary, "linux-x86_64")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    destination = output / flatpak_name(tag)
    if destination.exists():
        raise ValueError(f"Refusing to overwrite {destination}")
    with tempfile.TemporaryDirectory(prefix=".flatpak-", dir=output) as temporary:
        work = Path(temporary)
        stage, repo = work / "app", work / "repo"
        # The native release job already compiled the controller. Only the end-user
        # runtime is needed to assemble the bundle and check its dynamic dependencies.
        subprocess.run(["flatpak", "build-init", "--arch=x86_64", stage, FLATPAK_ID,
                        "org.gnome.Platform", "org.gnome.Platform", FLATPAK_RUNTIME_BRANCH], check=True)
        files = stage / "files"
        share = files / "share"
        packaging = ROOT / "packaging/flatpak"
        desktop = share / "applications" / f"{FLATPAK_ID}.desktop"
        metainfo = share / "metainfo" / f"{FLATPAK_ID}.metainfo.xml"
        for source, target in (
            (binary, files / "bin/overexile"),
            (packaging / desktop.name, desktop),
            (ROOT / "assets/overexile-icon.svg", share / f"icons/hicolor/scalable/apps/{FLATPAK_ID}.svg"),
            (ROOT / "LICENSE", share / "licenses" / FLATPAK_ID / "LICENSE"),
        ):
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
        (files / "bin/overexile").chmod(0o755)
        companion = share / "overexile"
        companion.mkdir()
        copy_browser_companion(companion)
        metainfo.parent.mkdir()
        date = datetime.now(timezone.utc).date().isoformat()
        template = (packaging / metainfo.name).read_text(encoding="utf-8")
        metainfo.write_text(template.replace("@VERSION@", version).replace("@DATE@", date), encoding="utf-8")
        subprocess.run(["desktop-file-validate", desktop], check=True)
        subprocess.run(["appstreamcli", "validate", "--no-net", metainfo], check=True)
        app_info = share / "app-info"
        compose = ["appstreamcli", "compose"]
        # 1.2 defaults to JPEG XL. Flatpak embeds PNG icons in single-file bundles.
        if "--image-format" in subprocess.check_output([*compose, "--help"], text=True):
            compose.append("--image-format=png")
        subprocess.run([*compose, "--no-net", "--prefix=/", "--origin=" + FLATPAK_ID,
                        "--data-dir", app_info / "xmls", "--icons-dir", app_info / "icons/flatpak",
                        files], check=True)

        # The game owns an X11 or XWayland window. Both capture and input tracking
        # use X11 even on a Wayland desktop. Limit file access to game settings.
        game_files = ["--filesystem=xdg-documents/My Games/Path of Exile:ro",
                      "--filesystem=xdg-documents/My Games/Path of Exile 2"]
        for steam in ("~/.local/share/Steam", "~/.steam/debian-installation",
                      "~/.var/app/com.valvesoftware.Steam/.local/share/Steam"):
            game_files.append(f"--filesystem={steam}/steamapps/libraryfolders.vdf:ro")
            for game_id, settings in (("238960", "Path of Exile:ro"), ("2694490", "Path of Exile 2"),
                                      ("2315204395", "Path of Exile 2")):
                documents = f"{steam}/steamapps/compatdata/{game_id}/pfx/drive_c/users/steamuser/Documents"
                game_files.append(f"--filesystem={documents}/My Games/{settings}")
        subprocess.run(["flatpak", "build-finish", "--command=overexile",
                        f"--sdk=org.gnome.Sdk/x86_64/{FLATPAK_RUNTIME_BRANCH}", "--socket=x11",
                        "--share=ipc", "--device=dri", "--share=network", "--talk-name=org.kde.StatusNotifierWatcher",
                        "--talk-name=org.freedesktop.ScreenSaver", *game_files, stage], check=True)
        actual = subprocess.check_output(["flatpak", "build", "--runtime", "--readonly", stage,
                                          "/app/bin/overexile", "--version"], text=True, timeout=30).strip()
        if actual != f"OverExile {version}":
            raise ValueError(f"Flatpak runtime returned unexpected version {actual!r}")
        subprocess.run(["flatpak", "build-export", repo, stage, "stable"], check=True)
        bundle = work / destination.name
        subprocess.run(["flatpak", "build-bundle", "--arch=x86_64",
                        "--runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo",
                        repo, bundle, FLATPAK_ID, "stable"], check=True)
        bundle.rename(destination)
    print(f"Packaged {destination} ({destination.stat().st_size:,} bytes)")


def checksums(args: argparse.Namespace) -> None:
    _, tag = release_version(args.version)
    output = args.output.resolve()
    expected = set(expected_assets(tag)) - {"SHA256SUMS"}
    actual = {entry.name for entry in output.iterdir() if entry.is_file()}
    if actual != expected:
        raise ValueError(f"Release archives missing or unexpected: missing={sorted(expected-actual)}, extra={sorted(actual-expected)}")
    lines = []
    for name in sorted(expected):
        path = output / name
        if path.stat().st_size == 0:
            raise ValueError(f"Empty release archive: {name}")
        lines.append(f"{digest(path)}  {name}\n")
    (output / "SHA256SUMS").write_text("".join(lines), encoding="ascii", newline="\n")
    print("Verified the four native archives and the Linux Flatpak and wrote SHA256SUMS.")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True, dest="command")
    validate = commands.add_parser("version", help="Validate the requested version against Cargo.toml.")
    validate.add_argument("--requested", default="")
    validate.add_argument("--event", type=Path)
    pack = commands.add_parser("package", help="Package a built native executable.")
    pack.add_argument("--version", required=True)
    pack.add_argument("--platform", choices=PLATFORMS, required=True)
    pack.add_argument("--binary", type=Path, required=True)
    pack.add_argument("--updater", type=Path, help="Built updater executable; defaults to the sibling of --binary.")
    pack.add_argument("--kde-helper", type=Path)
    pack.add_argument("--linux-baseline", choices=("26.04", "26.10"), default="26.04", help="Use 26.10 for a local fallback built on Ubuntu 26.10.")
    pack.add_argument("--webview2-loader", type=Path)
    pack.add_argument("--skip-smoke-test", action="store_true", help="Windows cross-build fallback only; never used in release CI.")
    pack.add_argument("--output", type=Path, default=ROOT / "dist")
    pack.add_argument("--archive-only", action="store_true", help="Only build the native archive on Linux.")
    flatpak = commands.add_parser("flatpak", help="Build the standalone Linux x86-64 Flatpak bundle.")
    flatpak.add_argument("--version", required=True)
    flatpak.add_argument("--binary", required=True, type=Path)
    flatpak.add_argument("--output", type=Path, default=ROOT / "dist")
    sums = commands.add_parser("checksums", help="Require every distribution and write checksums.")
    sums.add_argument("--version", required=True)
    sums.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    try:
        if args.command == "version":
            version, tag = release_version(requested_version(args.requested, args.event))
            print(f"version={version}\ntag={tag}")
        elif args.command == "package":
            package(args)
            if args.platform == "linux-x86_64" and not args.archive_only:
                package_flatpak(args)
        elif args.command == "flatpak":
            package_flatpak(args)
        else:
            checksums(args)
    except (OSError, ValueError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        print(f"Release packaging: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
