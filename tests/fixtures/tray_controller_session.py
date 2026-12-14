"""Exercise the actual planner-only controller on a private Xvfb/D-Bus session."""

import fcntl
import os
from pathlib import Path
import secrets
import subprocess
import sys
import time

import dbus
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
from tray_sni_session import MENU, SNI, Watcher


def check_flatpak_game_capture(command, profile):
    from Xlib import X, Xatom, display
    from gi.repository import GdkPixbuf

    # Publish a single game client on the fixture's private Xvfb display.
    # The app must see a window created outside its PID and filesystem namespaces.
    connection = display.Display()
    root = connection.screen().root
    clients = connection.intern_atom("_NET_CLIENT_LIST")
    window = root.create_window(20, 30, 800, 600, 0, X.CopyFromParent, background_pixel=0x24783C)
    try:
        window.set_wm_name("Path of Exile 2")
        window.map()
        root.change_property(clients, Xatom.WINDOW, 32, [window.id])
        connection.sync()
        frame = profile / "game.png"
        subprocess.run([*command, "--capture", str(frame)], check=True, timeout=15)
        pixels = GdkPixbuf.Pixbuf.new_from_file(str(frame))
        assert (pixels.get_width(), pixels.get_height()) == (800, 600)
        assert bytes(pixels.get_pixels()[:3]) == bytes.fromhex("24783c")
    finally:
        root.delete_property(clients)
        window.destroy()
        connection.close()


def main(executable, managed=False, qt=False, flatpak=False):
    root = Path(os.environ["OE_TRAY_CONTROLLER_TMP"])
    assert root.name.startswith("overexile-tray-controller.")
    assert Path(os.environ["HOME"]) == root / "home"
    assert Path(os.environ["XDG_RUNTIME_DIR"]) == root / "runtime"
    assert Path(os.environ["XAUTHORITY"]).parent.name.startswith("xvfb-run.")
    assert not os.environ.get("WAYLAND_DISPLAY")
    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    watcher = Watcher(bus)
    context = GLib.MainContext.default()
    profile = root / "profile"
    launch_env = os.environ.copy()
    launch_args = []
    command = [executable]
    if flatpak:
        # The fixture has its own X server and bus. There is no desktop document portal.
        documents = root / "home/Documents"
        games = documents / "My Games"
        poe1 = games / "Path of Exile"
        poe2 = games / "Path of Exile 2"
        poe1.mkdir(parents=True)
        poe2.mkdir()
        (poe1 / "settings.ini").write_text("test binding")
        (documents / "private.txt").write_text("outside the two game folders")
        (root / "config/user-dirs.dirs").write_text('XDG_DOCUMENTS_DIR="$HOME/Documents"\n')
        flatpak_run = ["flatpak", "run", "--user", "--no-documents-portal"]
        subprocess.run([*flatpak_run, "--command=sh", executable, "-eu", "-c", """
            games="$HOME/Documents/My Games"
            test "$(cat "$games/Path of Exile/settings.ini")" = "test binding"
            test ! -w "$games/Path of Exile/settings.ini"
            test ! -e "$HOME/Documents/private.txt"
            mkdir "$games/Path of Exile 2/BuildPlanner"
            echo "guide fixture" > "$games/Path of Exile 2/BuildPlanner/OverExile.build"
        """], check=True)
        assert (poe2 / "BuildPlanner/OverExile.build").read_text().strip() == "guide fixture"
        profile.mkdir()
        command = [*flatpak_run, f"--filesystem={profile}", executable]
        version = subprocess.check_output([*command, "--version"], text=True).strip()
        assert version.startswith("OverExile "), version
        check_flatpak_game_capture(command, profile)
    if managed:
        parent = Path(executable).resolve().parent.parent
        assert parent == root / "install"
        workspace = parent / (".overexile-update-" + secrets.token_hex(8))
        workspace.mkdir(mode=0o700)
        ack_path = workspace / "startup-ready"
        ack_token = secrets.token_hex(32)
        launch_env.update(OVEREXILE_UPDATE_ACK_PATH=str(ack_path), OVEREXILE_UPDATE_ACK_TOKEN=ack_token)
        launch_args.append("--start-paused")
    mode = ["--backend", "qt"] if qt else ["--planner-only"]
    with (root / "app.log").open("w") as log:
        child = subprocess.Popen([
            *command, *mode, "--no-auto-update",
            "--data-dir", str(profile), "--tree-data", str(root / "no-graph.json"),
            *launch_args,
        ], stdout=log, stderr=log, env=launch_env)

        def wait_for(description, predicate, timeout=15):
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                while context.pending():
                    context.iteration(False)
                if child.poll() is not None:
                    raise AssertionError(f"OverExile exited while waiting for {description}")
                if result := predicate():
                    return result
                time.sleep(0.05)
            raise AssertionError(f"Timed out waiting for {description}")

        try:
            wait_for("actual controller registration", lambda: watcher.items)
            assert len(watcher.items) == 1
            service, path = watcher.items[0]
            item = dbus.Interface(bus.get_object(service, path), "org.freedesktop.DBus.Properties")
            props = item.GetAll(SNI, timeout=4)
            assert props["Title"] == "OverExile"
            menu = dbus.Interface(bus.get_object(service, props["Menu"]), MENU)

            def rows():
                _, layout = menu.GetLayout(0, -1, dbus.Array([], signature="s"), timeout=4)
                return {str(p["label"]): (item_id, p) for item_id, p, _ in layout[2] if "label" in p}

            def row(label):
                return wait_for(label, lambda: rows().get(label))

            def click(label):
                menu.Event(row(label)[0], "clicked", dbus.Int32(0), dbus.UInt32(0), timeout=4)

            def mapped():
                result = subprocess.run(["xwininfo", "-name", "OverExile"], capture_output=True, text=True)
                return result.returncode == 0 and "Map State: IsViewable" in result.stdout

            if managed:
                row("Overlay: Paused")
                row("Updates: OverExile " + next(
                    label.removeprefix("OverExile v") for label in rows()
                    if label.startswith("OverExile v")
                ))
                wait_for("private native startup acknowledgment",
                         lambda: ack_path.is_file() and ack_path.read_text() == ack_token)
                wait_for("initially paused planner", lambda: not mapped())
                click("Show / resume")
            resumed = "Overlay: Waiting for Passives, Inventory or Skills" if qt else "Overlay: Standalone planner"
            row(resumed)
            if flatpak:
                row("OverExile v" + version.removeprefix("OverExile "))
                row("Updates: Flatpak · install new bundles from Releases")
            if not qt:
                wait_for("visible isolated planner", mapped)
            assert not row("Automatic updates")[1].get("enabled", True)
            click("Pause overlay")
            row("Overlay: Paused")
            wait_for("hidden planner", lambda: not mapped())
            click("Show / resume")
            row(resumed)
            if not qt:
                wait_for("restored planner", mapped)

            if managed:
                # The real worker writes the result only after it receives
                # this controller's acknowledgment.
                (profile / "update-result.json").write_text(
                    '{"success":true,"message":"Native startup verified."}'
                )
                row("Updates: Updated · Native startup verified.")
                assert not (profile / "update-result.json").exists()
            elif not flatpak:
                initial_status = next(label for label in rows() if label.startswith("Updates: "))
                click("Check for updates")

                def finished_check():
                    current = rows()
                    status = next(label for label in current if label.startswith("Updates: "))
                    return status != initial_status and "Checking" not in status and current["Check for updates"][1].get("enabled", True)

                wait_for("public release check completed", finished_check, 40)
                assert not row("Install update and restart")[1].get("enabled", True), "Source tree exposed installation"
            if flatpak:
                assert not row("Install update and restart")[1].get("enabled", True)
            click("Quit OverExile")
            assert child.wait(timeout=10) == 0
            with (profile / "session.lock").open("r+") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            print("Tray registration, planner visibility, pause/resume and clean quit passed.")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()


if __name__ == "__main__":
    main(sys.argv[1], "--managed" in sys.argv[2:], "--qt" in sys.argv[2:], "--flatpak" in sys.argv[2:])
