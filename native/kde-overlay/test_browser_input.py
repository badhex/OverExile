"""Native input regression on an isolated Xvfb display (not the user's desktop)."""
import ctypes as C
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import tempfile
import threading
import time

# Only the isolated X server created by xvfb-run may receive synthetic input.
assert os.environ.get("OVEREXILE_PRIVATE_XVFB") == "1"
assert int(os.environ["DISPLAY"].split(":")[-1].split(".")[0]) >= 90
assert os.environ.get("QT_QPA_PLATFORM") == "xcb"

x11 = C.CDLL("libX11.so.6")
xtst = C.CDLL("libXtst.so.6")
x11.XOpenDisplay.argtypes = [C.c_char_p]
x11.XOpenDisplay.restype = C.c_void_p
x11.XDefaultScreen.argtypes = [C.c_void_p]
x11.XDefaultScreen.restype = C.c_int
x11.XSetInputFocus.argtypes = [C.c_void_p, C.c_ulong, C.c_int, C.c_ulong]
x11.XFlush.argtypes = [C.c_void_p]
x11.XCloseDisplay.argtypes = [C.c_void_p]
x11.XStringToKeysym.argtypes = [C.c_char_p]
x11.XStringToKeysym.restype = C.c_ulong
x11.XKeysymToKeycode.argtypes = [C.c_void_p, C.c_ulong]
x11.XKeysymToKeycode.restype = C.c_ubyte
xtst.XTestFakeMotionEvent.argtypes = [C.c_void_p, C.c_int, C.c_int, C.c_int, C.c_ulong]
xtst.XTestFakeButtonEvent.argtypes = [C.c_void_p, C.c_uint, C.c_int, C.c_ulong]
xtst.XTestFakeKeyEvent.argtypes = [C.c_void_p, C.c_uint, C.c_int, C.c_ulong]


def click(display, x, y):
    xtst.XTestFakeMotionEvent(display, x11.XDefaultScreen(display), x, y, 0)
    xtst.XTestFakeButtonEvent(display, 1, 1, 0)
    xtst.XTestFakeButtonEvent(display, 1, 0, 0)
    x11.XFlush(display)


def key(display, text):
    code = x11.XKeysymToKeycode(display, x11.XStringToKeysym(text.encode("ascii")))
    assert code
    xtst.XTestFakeKeyEvent(display, code, 1, 0)
    xtst.XTestFakeKeyEvent(display, code, 0, 0)
    x11.XFlush(display)


with tempfile.TemporaryDirectory() as directory:
    log = open(Path(directory, "host.log"), "w")
    host = subprocess.Popen(["target/kde-overlay/overexile-kde-host"],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=log, text=True)
    events = queue.Queue()
    def read():
        for line in host.stdout:
            events.put(json.loads(line))
    threading.Thread(target=read, daemon=True).start()

    def send(cmd, **args):
        host.stdin.write(json.dumps({"cmd": cmd, **args}) + "\n")
        host.stdin.flush()

    def wait(predicate, timeout=5):
        expires = time.monotonic() + timeout
        while time.monotonic() < expires:
            try: event = events.get(timeout=.2)
            except queue.Empty: continue
            if predicate(event): return event
        raise AssertionError("Expected native browser event not received")

    def input_event(target):
        def matches(event):
            if event.get("kind") != "website": return False
            body = json.loads(event["body"])
            return body.get("type") == "native-input-test" and body.get("target") == target
        return json.loads(wait(matches)["body"])

    display = None
    try:
        send("init", data_dir=directory, url="https://app.solvedexile.com/poe2",
             script="", planner_only=False)
        send("configure", x=0, y=0, width=900, height=600)
        send("show", visible=True)
        wait(lambda e: e.get("kind") == "loaded", timeout=20)
        send("evaluate", id=1, script=r"""(() => {
          const css=document.createElement('style');
          css.textContent=`html,body{margin:0!important;background:transparent!important}
            body > :not(#native-input-fixture){display:none!important}
            #native-input-fixture{position:fixed;inset:0;z-index:2147483647}
            #native-input-fixture > *{position:absolute}`;
          document.head.append(css);
          const fixture=document.createElement('div');fixture.id='native-input-fixture';
          const panel=document.createElement('button'); panel.textContent='Panel';
          panel.style.cssText='left:20px;top:20px;width:120px;height:50px';
          const field=document.createElement('input');
          field.style.cssText='left:20px;top:90px;width:150px;height:50px';
          const center=document.createElement('div');
          center.style.cssText='left:400px;top:250px;width:100px;height:100px;background:transparent';
          const post=(target,e,value)=>window.ipc.postMessage(JSON.stringify({type:'native-input-test',
            target,trusted:e.isTrusted,value}));
          panel.onclick=e=>post('panel',e);
          center.onclick=e=>post('center',e);
          field.oninput=e=>post('field',e,field.value);
          fixture.append(panel,field,center);document.body.append(fixture);return true;
        })()""")
        assert wait(lambda e: e.get("kind") == "evaluation" and e.get("id") == 1)["value"] is True
        send("ready", ready=True)
        panel = {"x":0,"y":0,"width":200,"height":170}
        center = {"x":400,"y":250,"width":100,"height":100}
        send("regions", rects=[panel,center], visual_rects=[panel], mode="planning")
        time.sleep(.7)
        windows = subprocess.check_output(["xwininfo", "-root", "-tree"], text=True)
        match = re.search(r'(0x[0-9a-f]+)\s+"OverExile"', windows)
        assert match, windows
        display=x11.XOpenDisplay(None)
        assert display
        x11.XSetInputFocus(display, int(match.group(1),16), 2, 0)
        x11.XFlush(display)
        click(display, 70,45)
        assert input_event("panel")["trusted"] is True
        click(display, 450,300)
        assert input_event("center")["trusted"] is True
        click(display, 65,110)
        key(display, "x")
        actual=input_event("field")
        assert actual["trusted"] is True and actual["value"] == "x", actual
        # A tooltip-style visual crop must not turn the game centre into
        # an interactive browser area, even above a real DOM hit target.
        send("regions", rects=[panel], visual_rects=[panel,center], mode="game")
        time.sleep(.2)
        click(display,450,300)
        # The former planning hit target must no longer receive the pointer.
        expires=time.monotonic()+.7
        while time.monotonic()<expires:
            try: e=events.get(timeout=.1)
            except queue.Empty: continue
            if e.get("kind")=="website":
                body=json.loads(e["body"])
                assert body.get("target")!="center", "Visual-only crop captured game-mode center"
        print("Native pointer, transparent Planning center, keyboard and game-mode passthrough passed")
    finally:
        if display: x11.XCloseDisplay(display)
        if host.poll() is None:
            try: send("quit")
            except BrokenPipeError: pass
        try: host.stdin.close()
        except BrokenPipeError: pass
        try: host.wait(timeout=8)
        except subprocess.TimeoutExpired:
            host.kill();host.wait()
        log.close()
