"""Run the full GTK controller against a rendered passive tree in private KWin."""
import os
from pathlib import Path
import re
import subprocess
import time
import tkinter as tk


base = Path(os.environ["OE_GTK_TEST_DIR"])
assert base.name.startswith("overexile-gtk-stacking.")
assert Path(os.environ["HOME"]) == base / "home"
assert Path(os.environ["XDG_RUNTIME_DIR"]) == base / "runtime"
assert re.fullmatch(r":\d+(?:\.\d+)?", os.environ["DISPLAY"])
if os.environ.get("WAYLAND_DISPLAY"):
    assert os.environ["WAYLAND_DISPLAY"] == "overexile-gtk-stacking"
    assert (base / "runtime" / "overexile-gtk-stacking").is_socket()
else:
    assert Path(os.environ["XAUTHORITY"]).parent.name.startswith("xvfb-run.")

root = tk.Tk()
root.withdraw()
host = None


def wait_for(predicate, label, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        root.update()
        if value := predicate():
            return value
        if host is not None and host.poll() is not None:
            raise AssertionError(f"Controller exited {host.returncode} waiting for {label}")
        time.sleep(.08)
    raise AssertionError(label)


def prop(window, name):
    target = ["-root"] if window is None else ["-id", window]
    return subprocess.run(["xprop", *target, name], text=True, capture_output=True).stdout


def stack():
    return re.findall(r"0x[0-9a-f]+", prop(None, "_NET_CLIENT_LIST_STACKING"))


def named(title):
    return next((w for w in stack() if any(prop(w, key).strip().endswith(f' = "{title}"')
                for key in ("_NET_WM_NAME", "WM_NAME"))), None)


def client_size(window):
    info = subprocess.check_output(["xwininfo", "-id", window, "-stats"], text=True)
    return tuple(map(int, re.findall(r"^\s*(?:Width|Height): (\d+)$", info, re.M)))


def owner(window):
    value = prop(window, "WM_TRANSIENT_FOR")
    if "not found" in value or "no such atom" in value:
        return None
    match = re.search(r"window id # (0x[0-9a-f]+)", value)
    assert match, f"Could not read owner of {window}: {value!r}"
    return match.group(1)


def client(title, tree=False):
    widget = tk.Toplevel(root)
    widget.title(title)
    widget.geometry("900x600+0+0" if tree else "420x220+190+120")
    widget.resizable(False, False)
    if tree:
        canvas = tk.Canvas(widget, background="#101520", highlightthickness=0, borderwidth=0)
        canvas.pack(fill="both", expand=True)
        canvas.create_rectangle(372, 3, 528, 28, fill="#bba268", outline="")
        for top, bottom in [(10, 25), (75, 100)]:
            canvas.create_rectangle(765, top, 899, bottom, fill="#74543b", outline="")
    return widget


try:
    game = client("Path of Exile 2", tree=True)
    game_id = wait_for(lambda: named("Path of Exile 2"), "Missing game fixture")
    with (base / "host.log").open("w") as log:
        controller = os.environ.get("OVEREXILE_GTK_CONTROLLER", "target/release/overexile")
        host = subprocess.Popen([controller, "--backend", "gtk", "--no-auto-update", "--no-native-guide",
            "--data-dir", str(base / "profile"), "--tree-data", str(base / "unused-graph.json"),
            "--firefox-profile", str(base / "home" / "empty-firefox")],
            stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        overlay = wait_for(lambda: named("OverExile"), "GTK overlay did not map on the synthetic tree", 25)
        assert owner(overlay) == game_id, "Overlay has no owner relationship to the game"
        wait_for(lambda: client_size(overlay) == (game.winfo_width(), game.winfo_height()),
                 "GTK tooltip coordinates do not match the game client size")
        assert "_NET_WM_STATE_ABOVE" not in prop(overlay, "_NET_WM_STATE"), "Overlay is globally above applications"
        assert stack().index(game_id) < stack().index(overlay), "Overlay is below its game"
        foreign = client("Private unrelated application")
        foreign_id = wait_for(lambda: named("Private unrelated application"), "Missing unrelated window")
        foreign.lift()
        wait_for(lambda: stack().index(foreign_id) > stack().index(overlay), "Overlay covered foreground application")
        foreign.destroy()
        replacement = client("Path of Exile 2 (replacement)", tree=True)
        replacement_id = wait_for(lambda: named("Path of Exile 2 (replacement)"), "Missing replacement game")
        game.destroy()
        wait_for(lambda: owner(overlay) == replacement_id, "Overlay retained the old game")
        replacement.destroy()
        wait_for(lambda: owner(overlay) is None, "Closed game remained the owner")
        (base / "passed").touch()
finally:
    if host:
        host.terminate()
        try:
            host.wait(3)
        except subprocess.TimeoutExpired:
            host.kill()
            host.wait()
    root.destroy()
