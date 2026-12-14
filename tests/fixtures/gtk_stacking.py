"""Run the full GTK controller against a rendered passive tree in private KWin."""
import os
from contextlib import closing
from io import BytesIO
from pathlib import Path
import re
import subprocess
import time
import tkinter as tk
from unittest.mock import patch

from PIL import Image
from Xlib import X, XK, display
from Xlib.ext import xtest


base = Path(os.environ["OE_GTK_TEST_DIR"])
assert base.name.startswith("overexile-gtk-stacking.")
assert Path(os.environ["HOME"]) == base / "home"
assert Path(os.environ["XDG_RUNTIME_DIR"]) == base / "runtime"
assert re.fullmatch(r":\d+(?:\.\d+)?", os.environ["DISPLAY"])
if os.environ.get("WAYLAND_DISPLAY"):
    assert os.environ["WAYLAND_DISPLAY"] == "overexile-gtk-stacking"
    assert (base / "runtime" / "overexile-gtk-stacking").is_socket()
    assert Path(os.environ["OE_GTK_OUTER_AUTH"]).parent.name.startswith("xvfb-run.")
    assert re.fullmatch(r":\d+(?:\.\d+)?", os.environ["OE_GTK_OUTER_DISPLAY"])
    assert os.environ["OE_GTK_OUTER_DISPLAY"] != os.environ["DISPLAY"]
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


def refresh_game(widget):
    widget.lift()
    widget.focus_force()
    root.update()
    # Input-triggered capture needs a release on this fixture's private display.
    outer = os.environ.get("OE_GTK_OUTER_DISPLAY") if os.environ.get("WAYLAND_DISPLAY") else None
    credentials = {"DISPLAY": outer, "XAUTHORITY": os.environ["OE_GTK_OUTER_AUTH"]} if outer else {}
    with patch.dict(os.environ, credentials), closing(display.Display(outer)) as connection:
        if outer:
            windows = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True)
            match = re.search(r'(0x[0-9a-f]+)\s+"KDE Wayland Compositor[^"\n]*".*1280x800', windows)
            assert match, f"Private outer KWin window unavailable: {windows}"
            compositor = connection.create_resource_object("window", int(match.group(1), 16))
            compositor.set_input_focus(X.RevertToParent, X.CurrentTime)
            compositor.warp_pointer(160, 160)
        key = connection.keysym_to_keycode(XK.string_to_keysym("Shift_L"))
        xtest.fake_input(connection, X.KeyPress, key)
        connection.sync()
        time.sleep(.05)
        xtest.fake_input(connection, X.KeyRelease, key)
        connection.sync()


def client(title, tree=False, skills=False):
    widget = tk.Toplevel(root)
    widget.title(title)
    widget.geometry("960x540+0+0" if tree else "420x220+190+120")
    widget.resizable(False, False)
    if tree:
        canvas = tk.Canvas(widget, background="#101520", highlightthickness=0, borderwidth=0)
        canvas.pack(fill="both", expand=True)
        canvas.create_rectangle(372, 3, 528, 28, fill="#bba268", outline="")
        for top, bottom in [(10, 25), (75, 100)]:
            canvas.create_rectangle(765, top, 899, bottom, fill="#74543b", outline="")
        if skills:
            # Open Skills first, so the controller maps its first GTK frame
            # with keyboard focus reserved for the fullscreen game.
            def box(x, y, w, h, color="#5c4b32"):
                canvas.create_rectangle(x, y, x+w, y+h, fill=color, outline="")
            box(0, 0, 333, 452, "#11100e")
            box(104, 27, 124, 15, "#e5c783")
            with Image.open(Path(__file__).with_name("panel-title-glyphs.png")) as glyphs:
                ink = glyphs.crop((0, 0, 180, 25)).convert("L").resize((68, 10), Image.Resampling.BILINEAR)
            label = Image.new("RGB", ink.size, "#e5c783")
            label.paste((0, 0, 0), mask=ink)
            pixels = BytesIO()
            label.save(pixels, format="PPM")
            canvas.skills_title = tk.PhotoImage(data=pixels.getvalue(), format="PPM")
            canvas.create_image(132, 30, anchor="nw", image=canvas.skills_title)
            box(309, 29, 10, 10, "#891f0c")
            box(7, 447, 319, 2)
            for y in (45, 47, 74, 78):
                box(5, y, 323, 2)
            for top in range(91, 425, 74):
                for y in (top, top + 26, top + 63):
                    if y < 425:
                        box(25, y, 283, 2)
    return widget


try:
    game = client("Path of Exile 2", tree=True, skills=True)
    game_id = wait_for(lambda: named("Path of Exile 2"), "Missing game fixture")
    with (base / "host.log").open("w") as log:
        controller = os.environ.get("OVEREXILE_GTK_CONTROLLER", "target/release/overexile")
        host = subprocess.Popen([controller, "--backend", "gtk", "--no-auto-update", "--no-native-guide",
            "--data-dir", str(base / "profile"), "--tree-data", str(base / "unused-graph.json"),
            "--firefox-profile", str(base / "home" / "empty-firefox")],
            stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        wait_for(lambda: "tray icon ready" in (base / "host.log").read_text(), "Controller did not start")
        refresh_game(game)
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
        wait_for(lambda: "panel=Some(Skills)" in (base / "host.log").read_text(), "Skills did not open")
        assert "input or input focus: False" in prop(overlay, "WM_HINTS"), "GTK re-enabled keyboard focus on first draw"
        foreign.destroy()
        replacement = client("Path of Exile 2 (replacement)", tree=True, skills=True)
        replacement_id = wait_for(lambda: named("Path of Exile 2 (replacement)"), "Missing replacement game")
        game.destroy()
        refresh_game(replacement)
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
