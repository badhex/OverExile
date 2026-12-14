#!/usr/bin/env python3
"""Exercise actual sign-in entry and cancellation on an isolated X server.

Requires network access; does not sign in, enter account data, read cookies,
or copy sessions. Run with OVEREXILE_PRIVATE_XVFB=1 QT_QPA_PLATFORM=xcb
xvfb-run -a -s '-screen 0 1920x1080x24' python3 native/kde-overlay/test_auth_flow.py.
"""
import ctypes as C
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import sys
import tempfile
import threading
import time

assert os.environ.get("OVEREXILE_PRIVATE_XVFB") == "1"
assert int(os.environ["DISPLAY"].split(":")[-1].split(".")[0]) >= 90
assert os.environ.get("QT_QPA_PLATFORM") == "xcb"
ROOT = Path(__file__).resolve().parents[2]
HOST = os.environ.get("OVEREXILE_KDE_HOST", ROOT / "target/kde-overlay/overexile-kde-host")

x11=C.CDLL("libX11.so.6")
xtst=C.CDLL("libXtst.so.6")
x11.XOpenDisplay.argtypes=[C.c_char_p];x11.XOpenDisplay.restype=C.c_void_p
x11.XSetInputFocus.argtypes=[C.c_void_p,C.c_ulong,C.c_int,C.c_ulong]
x11.XFlush.argtypes=[C.c_void_p]
x11.XCloseDisplay.argtypes=[C.c_void_p]
xtst.XTestFakeMotionEvent.argtypes=[C.c_void_p,C.c_int,C.c_int,C.c_int,C.c_ulong]
xtst.XTestFakeButtonEvent.argtypes=[C.c_void_p,C.c_uint,C.c_int,C.c_ulong]


def windows():
    return subprocess.check_output(["xwininfo","-root","-tree"],text=True)


def find_window(title):
    for line in windows().splitlines():
        caption, _, properties = line.partition(' (')
        # Qt also creates an unmapped 1x1 window titled "OverExile".
        if title in caption and properties.startswith('"overexile-kde-host"'):
            match=re.search(r"0x[0-9a-fA-F]+",line)
            if match:return int(match.group(),16)
    return None


def position(wid):
    info=subprocess.check_output(["xwininfo","-id",hex(wid)],text=True)
    return [int(re.search(rf"{key}:\s*(-?\d+)",info).group(1)) for key in ("Absolute upper-left X","Absolute upper-left Y","Width","Height")]


def click(wid,x,y):
    a,b,_,_=position(wid)
    d=x11.XOpenDisplay(None);assert d
    try:
        x11.XSetInputFocus(d,wid,1,0)
        xtst.XTestFakeMotionEvent(d,-1,a+round(x),b+round(y),0)
        xtst.XTestFakeButtonEvent(d,1,1,0);xtst.XTestFakeButtonEvent(d,1,0,0)
        x11.XFlush(d)
    finally:x11.XCloseDisplay(d)


def click_screen(x,y):
    d=x11.XOpenDisplay(None);assert d
    try:
        xtst.XTestFakeMotionEvent(d,-1,round(x),round(y),0)
        xtst.XTestFakeButtonEvent(d,1,1,0);xtst.XTestFakeButtonEvent(d,1,0,0)
        x11.XFlush(d)
    finally:x11.XCloseDisplay(d)


with tempfile.TemporaryDirectory(prefix="overexile-auth-test-") as folder:
    tmp=Path(folder); log=(tmp/"host.log").open("w")
    fixture=None;child_env=None
    if "--return-fixture" in sys.argv:
        from test_auth_return import local_provider, exercise
        fixture,child_env=local_provider(tmp)
    host=subprocess.Popen([str(HOST)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log,text=True,env=child_env)
    events=queue.Queue();seen=[];seq=0;accepted_reloads=[]
    def read():
        for line in host.stdout:
            event=json.loads(line)
            if event.get("kind")=="reload-accepted":
                accepted_reloads.append(event.get("update_token",""))
            events.put(event)
    threading.Thread(target=read,daemon=True).start()
    def send(cmd,**args):
        host.stdin.write(json.dumps({"cmd":cmd,**args})+"\n");host.stdin.flush()
    def wait(predicate,timeout=25):
        expiry=time.monotonic()+timeout
        while time.monotonic()<expiry:
            assert host.poll() is None,"KDE host terminated during sign-in"
            try:e=events.get(timeout=.2)
            except queue.Empty:continue
            seen.append(e.get("kind"))
            if predicate(e):return e
        raise AssertionError("Expected sign-in event not received")
    def ev(js):
        global seq
        seq+=1;send("evaluate",id=seq,script=js)
        return wait(lambda e:e.get("kind")=="evaluation" and e.get("id")==seq,10).get("value")
    def wait_dom(js,timeout=20):
        deadline=time.monotonic()+timeout
        while time.monotonic()<deadline:
            result=ev(js)
            if result:return result
            time.sleep(.2)
        raise AssertionError("Expected site control not present")
    def show_main():
        send("ready",ready=True)
        send("regions",mode="planner",rects=[{"x":0,"y":0,"width":1600,"height":900}])
        send("show",visible=True)
    try:
        script="" if fixture else "window.__overexileStartMode='game';window.__overexileChannel='"+"a"*64+"';\n"+(ROOT/"assets/bridge.js").read_text()
        send("init",data_dir=str(tmp/"profile"),url="https://app.solvedexile.com/poe2",script=script,planner_only=False)
        send("configure",x=0,y=0,width=1600,height=900)
        wait(lambda e:e.get("kind")=="loaded",40);show_main()
        if fixture:
            def geometry(title):
                wid=find_window(title)
                if wid and "IsViewable" in subprocess.check_output(["xwininfo","-id",hex(wid)],text=True):
                    return position(wid)
            def wait_for(check,message):
                deadline=time.monotonic()+12
                while time.monotonic()<deadline:
                    if value:=check():return value
                    time.sleep(.08)
                raise AssertionError(message)
            exercise(ev,wait_for,geometry,click_screen,show_main,send,lambda: list(accepted_reloads))
            sys.exit(0)
        wait_dom("!!document.querySelector('[data-testid=account-menu-button]')")
        # Complete the disposable first-run setup without importing any build.
        for _ in range(25):
            start=ev("(()=>{const b=document.querySelector('[data-testid=first-run-fresh]');if(!b)return false;b.click();return true})()")
            if start:break
            time.sleep(.2)
        for _ in range(20):
            cancel=ev("(()=>{const b=[...document.querySelectorAll('[data-testid=character-setup-modal] button')].find(x=>x.textContent.trim()==='Cancel');if(!b)return false;b.click();return true})()")
            if cancel:break
            time.sleep(.2)
        wait_dom("(()=>{const b=document.querySelector('[data-testid=account-menu-button]');if(!b)return false;b.click();return true})()")
        wait_dom("(()=>{const b=document.querySelector('[data-testid=settings-login]');if(!b)return false;b.click();return true})()")
        button=wait_dom("(()=>{const b=document.querySelector('[data-testid=signin-poe]');if(!b)return null;const r=b.getBoundingClientRect();return r.width>0?[r.x+r.width/2,r.y+r.height/2]:null})()")
        # The provider request must originate from real input on this private display.
        main=find_window('"OverExile"');assert main,windows()
        print("Native main window",hex(main),position(main),"provider button",button,flush=True)
        click(main,*button)
        wait(lambda e:e.get("kind")=="authentication" and e.get("active") is True)
        deadline=time.monotonic()+20;wid=None
        while time.monotonic()<deadline:
            wid=find_window("OverExile sign-in — https://www.pathofexile.com")
            if wid:break
            time.sleep(.2)
        assert wid,"Official Path of Exile provider window was not shown"
        assert ev("location.origin==='https://app.solvedexile.com'") is True,"main planner was replaced by the provider"
        assert ev("""(() => {
          window.__privateAuthDraft='unsaved planner edit';
          window.__privateDraftGuard=e=>{e.preventDefault();e.returnValue='';};
          window.addEventListener('beforeunload',window.__privateDraftGuard);
          return true;
        })()""")
        print("PASS actual sign-in opens the official provider in a separate native window",flush=True)
        _,_,w,_=position(wid);click(wid,w-90,34)
        wait(lambda e:e.get("kind")=="authentication" and e.get("active") is False)
        time.sleep(.4)
        assert ev("window.__privateAuthDraft") == "unsaved planner edit", "Cancel replaced the unsaved planner"
        wait_dom("!!document.querySelector('header:is([data-testid=desk-toolbar],.desk-toolbar)')")
        print("PASS cancelling authentication returns to the live planner",flush=True)
        ev("window.removeEventListener('beforeunload',window.__privateDraftGuard);true")
        # A rejected navigation must not reset the visible document's readiness.
        seen.clear();ev("(()=>{location.href='https://example.invalid/';return true})()")
        deadline=time.monotonic()+1.5
        while time.monotonic()<deadline:
            try:e=events.get(timeout=.1);seen.append(e.get("kind"))
            except queue.Empty:pass
        assert "navigation" not in seen,"rejected external navigation reset the visible document"
        assert ev("location.origin==='https://app.solvedexile.com'") is True
        print("PASS rejected redirects do not hide or replace the planner",flush=True)
    finally:
        if fixture:fixture.shutdown();fixture.server_close()
        try:send("quit")
        except (BrokenPipeError,OSError):pass
        try:host.wait(timeout=10)
        except subprocess.TimeoutExpired:host.terminate()
        log.close()
        for line in (tmp/'host.log').read_text(errors='replace').splitlines():
            if line.startswith('OverExile: authentication request') or line.startswith('OverExile: blocked top-level navigation') or ('qrc:/browser.qml' in line and 'Error' in line):print(line)
        if host.returncode not in (0,None):
            # Never dump provider URLs or page data into the test log.
            print(f"Host exit code: {host.returncode}")
