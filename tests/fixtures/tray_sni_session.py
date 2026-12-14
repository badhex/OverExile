"""Drive OverExile's SNI menu on the private bus created by the Rust tray test.

Requires Python's dbus and GLib bindings. Do not run against a desktop session.
This fixture acts as a notification-area host, never as an OverExile controller.
"""

import json
import os
from pathlib import Path
import subprocess
import sys
import time

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib


WATCHER = "org.kde.StatusNotifierWatcher"
SNI = "org.kde.StatusNotifierItem"
MENU = "com.canonical.dbusmenu"


class Watcher(dbus.service.Object):
    def __init__(self, bus):
        self.name = dbus.service.BusName(WATCHER, bus=bus, do_not_queue=True)
        super().__init__(self.name, "/StatusNotifierWatcher")
        self.items = []

    @dbus.service.method(
        WATCHER, in_signature="s", out_signature="", sender_keyword="sender"
    )
    def RegisterStatusNotifierItem(self, service, sender):
        # SNI accepts either a bus name or an object path on the sender.
        if service.startswith("/"):
            self.items.append((sender, service))
        else:
            self.items.append((service, "/StatusNotifierItem"))


def run(executable, test_name, version):
    if os.environ.get("OVEREXILE_TRAY_FIXTURE") != "1":
        raise RuntimeError("Run the ignored Rust tray test, which creates a private bus")

    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    watcher = Watcher(bus)
    context = GLib.MainContext.default()
    environment = dict(os.environ)
    environment["OVEREXILE_TRAY_FIXTURE_BUS"] = environment["DBUS_SESSION_BUS_ADDRESS"]
    child = subprocess.Popen(
        [executable, "--ignored", "--exact", test_name, "--nocapture"],
        env=environment,
    )

    def wait_for(description, predicate):
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            while context.pending():
                context.iteration(False)
            if child.poll() is not None:
                raise AssertionError(f"Tray fixture exited while waiting for {description}")
            if result := predicate():
                return result
            time.sleep(0.025)
        raise AssertionError(f"Timed out waiting for {description}")

    try:
        wait_for("SNI registration", lambda: watcher.items)
        assert len(watcher.items) == 1
        service, item_path = watcher.items[0]
        sni = dbus.Interface(
            bus.get_object(service, item_path), "org.freedesktop.DBus.Properties"
        )
        properties = sni.GetAll(SNI, timeout=4)
        assert properties["Title"] == "OverExile"
        assert properties["Status"] == "Active"
        (width, height, pixels), = properties["IconPixmap"]
        assert (width, height, len(pixels)) == (32, 32, 32 * 32 * 4)
        assert any(pixels[::4]) and not all(pixels[::4])
        normal_icon = bytes(pixels)
        assert properties["ToolTip"][3] == "OverExile"

        menu = dbus.Interface(
            bus.get_object(service, properties["Menu"]), MENU
        )

        def rows():
            _, root = menu.GetLayout(0, -1, dbus.Array([], signature="s"), timeout=4)
            return {
                str(props["label"]): (item_id, props)
                for item_id, props, _ in root[2]
                if "label" in props
            }

        def row(label):
            return wait_for(label, lambda: rows().get(label))

        def enabled(label):
            return row(label)[1].get("enabled", True)

        def click(label):
            menu.Event(
                row(label)[0], "clicked", dbus.Int32(0), dbus.UInt32(0), timeout=4
            )

        header = f"OverExile v{version}"
        assert not enabled(header)
        assert not enabled("Overlay: Waiting for game")
        assert not enabled("Updates: No pending update")
        assert enabled("Pause overlay")
        assert enabled("Check for updates")
        assert not enabled("Install update and restart")
        assert row("Automatic updates")[1]["toggle-state"] == 1

        click("Show / resume")
        assert not enabled("Overlay: Resumed")
        click("Pause overlay")
        assert not enabled("Overlay: Paused")
        assert not enabled("Pause overlay")
        assert enabled("Show / resume")

        # Activation of the icon itself must not undo a pause. Only the
        # explicit menu actions are routed to the controller.
        dbus.Interface(bus.get_object(service, item_path), SNI).Activate(0, 0, timeout=4)

        click("Check for updates")
        assert not enabled("Updates: Ready: v0.2.0")
        assert not enabled("Check for updates")
        ready_label = "Update ready — restart OverExile"
        assert not enabled(ready_label)

        def ready_icon(tooltip="OverExile — update ready"):
            current = sni.GetAll(SNI, timeout=4)
            pixels = bytes(current["IconPixmap"][0][2])
            if (
                pixels != normal_icon
                and current["ToolTip"][3] == tooltip
            ):
                return pixels
            return None

        badge = wait_for("update-ready icon and tooltip", ready_icon)

        catalog = Path(__file__).resolve().parents[2] / "assets/overlay-locales.json"
        french = json.loads(catalog.read_text())["fr"]
        restart_id = row(ready_label)[0]
        click("Automatic updates")
        wait_for(
            "unchecked automatic updates",
            lambda: row(french["Automatic updates"])[1]["toggle-state"] == 0,
        )

        translated_ready = french[ready_label]
        assert translated_ready != ready_label
        wait_for("enabled localized restart action", lambda: enabled(translated_ready))
        assert row(translated_ready)[0] == restart_id
        assert wait_for("localized update tooltip", lambda: ready_icon(french["OverExile — update ready"])) == badge

        click(translated_ready)
        assert not enabled("Updates: Installing")
        assert not enabled("Install update and restart")

        def normal_icon_restored():
            current = sni.GetAll(SNI, timeout=4)
            return (
                bytes(current["IconPixmap"][0][2]) == normal_icon
                and current["ToolTip"][3] == "OverExile"
            )

        wait_for("normal icon and tooltip restored", normal_icon_restored)

        click("Open release page")
        assert not enabled("Updates: Release page requested")
        assert not enabled(header)
        click("Quit OverExile")
        assert child.wait(timeout=8) == 0
        print("Private SNI registration, menu refresh, and all tray actions verified")
    finally:
        if child.poll() is None:
            child.kill()
        child.wait()


if __name__ == "__main__":
    run(*sys.argv[1:])
