"""Regression test for changing the layer surface's target output and input region."""
import base64
import json
import struct
import zlib
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time



def png_fixture():
    # A 4×4 opaque color image; this verifies the same image transfer contract
    # as the site's RGBA capture without modifying its live planner.
    def chunk(kind, content):
        return (struct.pack(">I", len(content)) + kind + content
                + struct.pack(">I", zlib.crc32(kind + content)))
    rows = b"".join(b"\0" + bytes([31, 155, 219, 255]) * 4 for _ in range(4))
    png = (b"\x89PNG\r\n\x1a\n"
           + chunk(b"IHDR", struct.pack(">IIBBBBB", 4, 4, 8, 6, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(rows))
           + chunk(b"IEND", b""))
    return "data:image/png;base64," + base64.b64encode(png).decode("ascii")


tmp = Path(os.environ["OE_TMP"])
with (tmp / "host.log").open("w") as log:
    host = subprocess.Popen(
        [os.environ.get("OVEREXILE_KDE_HOST", "target/kde-overlay/overexile-kde-host")],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True,
        env=dict(os.environ, WAYLAND_DEBUG="client"),
    )
    events = queue.Queue()
    received = []

    def reader():
        for line in host.stdout:
            event = json.loads(line)
            if event.get("kind") == "website":
                body = json.loads(event["body"])
                print("website", body.get("type"), body.get("viewport"), flush=True)
            else:
                print(event["kind"], event, flush=True)
            received.append(event)
            events.put(event)

    threading.Thread(target=reader, daemon=True).start()
    def send(cmd, **args):
        host.stdin.write(json.dumps({"cmd": cmd, **args}) + "\n")
        host.stdin.flush()

    def wait_event(start, kind, **fields):
        deadline = time.monotonic() + 5
        while host.poll() is None and time.monotonic() < deadline:
            for event in received[start:]:
                if event["kind"] == kind and all(event.get(k) == v for k, v in fields.items()):
                    return event
            time.sleep(.025)
        raise AssertionError(f"Missing {kind} {fields} after event {start} (exit {host.poll()})")

    def check_output_reconnect():
        # Only change outputs on the disposable virtual compositor created by the wrapper.
        runtime = tmp / "runtime"
        assert tmp.name.startswith("overexile-kwin-test.") and Path(os.environ["XDG_RUNTIME_DIR"]) == runtime
        assert os.environ["WAYLAND_DISPLAY"] == "overexile-test" and (runtime / "overexile-test").is_socket()
        outputs = json.loads(subprocess.check_output(["kscreen-doctor", "-j"]))["outputs"]
        assert len(outputs) == 2 and all(o["enabled"] and o["name"].startswith("Virtual-") for o in outputs)
        target = next(o["name"] for o in outputs if o["pos"]["x"] == 1000)
        path = tmp / "host.log"

        def change_output(action):
            start = len(received)
            subprocess.run(["kscreen-doctor", f"output.{target}.{action}"], check=True, timeout=5)
            wait_event(start, "outputs-changed")

        def evaluate(id, script):
            start = len(received)
            send("evaluate", id=id, script=script)
            return wait_event(start, "evaluation", id=id)["value"]

        assert evaluate(1, "window.testUnsavedNote = 'unfinished note'") == "unfinished note"
        start = path.stat().st_size
        change_output("disable")
        # A stale game frame may still refer to the disconnected output.
        send("configure", x=1050, y=20, width=900, height=600)
        send("unconfigure")
        change_output("enable")
        assert evaluate(2, "window.testUnsavedNote") == "unfinished note"
        idle = path.read_bytes()[start:].decode(errors="replace")
        assert len(re.findall(r"zwlr_layer_surface_v1#\d+\.destroy\(\)", idle)) == 2
        assert "get_layer_surface(" not in idle, "Mapped without a game on a usable output"

        start = len(received)
        trace_start = path.stat().st_size
        send("configure", x=1050, y=20, width=900, height=600)
        wait_event(start, "geometry", width=900, height=600)
        assert evaluate(3, "window.testUnsavedNote") == "unfinished note"
        resumed = path.read_bytes()[trace_start:].decode(errors="replace")
        for role in ("utility", "overexile"):
            assert len(re.findall(rf'get_layer_surface\([^\n]+1, "{role}"\)', resumed)) == 1

    try:
        script = ("window.__overexileStartMode='game';"
                  "window.__overexileChannel='" + "a" * 64 + "';\n"
                  + Path("assets/bridge.js").read_text())
        send("init", data_dir=str(tmp / "profile"), url="https://app.solvedexile.com/poe2",
             script=script, planner_only=False)
        send("regions", rects=[])
        # Even an early show request must never map the default-sized
        # surface; wait for the actual target geometry first.
        send("show", visible=True)
        time.sleep(.15)
        send("show", visible=False)
        send("configure", x=1050, y=20, width=900, height=600)
        # The overlay is initially transparent and not ready. It must still
        # have a live CSS viewport and send its first layout snapshot, or
        # the controller can never declare it ready.
        deadline = time.monotonic() + 12
        snapshot = None
        while time.monotonic() < deadline:
            try:
                event = events.get(timeout=.3)
            except queue.Empty:
                if host.poll() is not None:
                    break
                continue
            if event.get("kind") != "website":
                continue
            body = json.loads(event["body"])
            if body.get("type") == "snapshot" and body.get("viewport") == [900,600]:
                snapshot = body
                break
        assert snapshot is not None, "No live layout before ready"
        assert snapshot.get("channel") == "a" * 64

        def opacity():
            send("script", script="window.ipc.postMessage(JSON.stringify({type:'opacity',"
                 "opacity:getComputedStyle(document.documentElement).opacity}));")
            expiry = time.monotonic() + 3
            while time.monotonic() < expiry:
                try:
                    event = events.get(timeout=.2)
                except queue.Empty:
                    continue
                if event.get("kind") == "website":
                    body = json.loads(event["body"])
                    if body.get("type") == "opacity":
                        return body.get("opacity")
            raise AssertionError("No opacity diagnostic came from the live page")

        assert opacity() == "0", "The loading page remains visible before ready"
        # The prospective layout may arrive before the document finishes.
        # A stale ready command during an accepted load cannot authorize it.
        deadline = time.monotonic() + 12
        while not any(event.get("kind") == "loaded" for event in received) and time.monotonic() < deadline:
            time.sleep(.05)
        assert any(event.get("kind") == "loaded" for event in received), "Live document did not finish loading"
        send("show", visible=True)
        send("ready", ready=True)
        # The page must become visible without changing its viewport.
        assert opacity() == "1", "The ready page remains transparent"
        send("regions", rects=[{"x":10,"y":20,"width":200,"height":200}])
        send("site-image", frame_id=42, data_url=png_fixture())
        source = {"frame_id":42, "matrix":[1,0,0,1,0,0],
                  "source_rect":{"x":0,"y":0,"width":900,"height":600},
                  "clip":{"x":200,"y":0,"width":700,"height":600},
                  "nodes":[{"x":400,"y":300,"r":14,"kind":"site","color":"#ffd36c"}],
                  "paths":[]}
        send("projection", projection=source, generation=1)
        time.sleep(.4)
        source["nodes"][0]["x"] = 500
        send("projection", projection=source, generation=2)
        time.sleep(.4)
        send("projection", projection=None, generation=3)
        # Logical hide/show must leave both correctly-sized layer surfaces
        # mapped, with no stale pixels or input during the hidden interval.
        time.sleep(2)
        before_hide=(tmp/"host.log").stat().st_size
        send("show", visible=False)
        time.sleep(.3)
        hidden_trace=(tmp/"host.log").read_bytes()[before_hide:].decode(errors="replace")
        assert "get_layer_surface(" not in hidden_trace,"Logical hide recreated a layer surface"
        assert not re.search(r"zwlr_layer_surface_v1#\d+\.destroy\(",hidden_trace),"Logical hide unmapped a layer surface"
        masks=re.findall(r"wl_surface#\d+\.set_input_region\((wl_region#\d+)\)",hidden_trace)
        assert masks,"Logical hide did not replace input region"
        for mask in masks:
            adds=re.findall(re.escape(mask)+r"\.add\((-?\d+), (-?\d+), (\d+), (\d+)\)",hidden_trace)
            assert all(int(x)+int(w)<=0 or int(y)+int(h)<=0 for x,y,w,h in adds),"Hidden layer still accepts pointer input"
        send("show", visible=True)
        send("regions", rects=[{"x":1,"y":2,"width":150,"height":150}])
        time.sleep(1)
        trace = (tmp / "host.log").read_text()
        check_output_reconnect()
        send("quit")
    finally:
        host.stdin.close()
        try:
            host.wait(timeout=8)
        except subprocess.TimeoutExpired:
            host.kill()
            host.wait()
    print("status", host.returncode, flush=True)
    assert host.returncode == 0, "The layer-shell host crashed or failed"
    assert any(e.get("kind") == "geometry" and e.get("width") == 900
               and e.get("height") == 600 for e in received)
assert "get_layer_surface" in trace, "The host did not create a layer surface"
native = re.search(r'get_layer_surface\(new id (zwlr_layer_surface_v1#\d+), (wl_surface#\d+), .*?, 1, "utility"\)', trace)
assert native, "The separate native projection surface was never created"
assert trace.index('"utility"') < trace.index('1, "overexile"'), "Projection must map before site panels"
assert len(re.findall(r'get_layer_surface\([^\n]+1, "overexile"\)',trace))==1,"Browser remapped on logical show/hide"
assert len(re.findall(r'get_layer_surface\([^\n]+1, "utility"\)',trace))==1,"Projection remapped on logical show/hide"
for layer in re.findall(r'get_layer_surface\(new id (zwlr_layer_surface_v1#\d+),[^\n]+1, "(?:overexile|utility)"\)',trace):
    sizes=re.findall(re.escape(layer)+r'\.set_size\((\d+), (\d+)\)',trace)
    assert sizes and sizes[0]==("900","600"),f"Layer initially mapped at wrong size: {sizes[:3]}"
role, surface = native.groups()
assert f"{role}.set_keyboard_interactivity(0)" in trace, "Projection requested keyboard input"
assert len(re.findall(re.escape(surface) + r"\.attach\(wl_buffer#", trace)) >= 3, "Projection did not commit current/cleared buffers"
# The projection uses an input-empty region, not a noninteractive website mask.
input_region = re.search(re.escape(surface) + r"\.set_input_region\((wl_region#\d+)\)", trace)
assert input_region, "Projection did not set a native input region"
assert f"{input_region.group(1)}.add(" not in trace[:input_region.end()], "Projection accepts pointer input"
print("Virtual KWin configure-first map-once, independent raster commits and logical visibility passed", flush=True)
print("Virtual KWin output loss, tray-only wait and planner document recovery passed", flush=True)
