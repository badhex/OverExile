"""Scoped KDE global accelerator registration/activation in a private compositor."""
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time

root=Path(os.environ["OE_TMP"])
assert root.name.startswith("overexile-hotkey-test.")
assert os.environ.get("WAYLAND_DISPLAY")=="overexile-hotkey-test"
assert Path(os.environ["XDG_RUNTIME_DIR"]).parent == root
assert re.fullmatch(r':\d+(?:\.\d+)?', os.environ['DISPLAY'])
parent = int(Path(f'/proc/{os.getppid()}/stat').read_text().rsplit(')', 1)[1].split()[1])
owner = subprocess.check_output(['gdbus','call','--session','--dest','org.freedesktop.DBus',
    '--object-path','/org/freedesktop/DBus','--method','org.freedesktop.DBus.GetConnectionUnixProcessID',
    'org.kde.KWin'], text=True)
assert owner.strip() == f'(uint32 {parent},)' and Path(f'/proc/{parent}/comm').read_text().strip() == 'kwin_wayland'
game = subprocess.Popen(['xmessage', '-title', 'Path of Exile 2', 'Private shortcut fixture'])
def game_id():
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        prop = subprocess.check_output(['xprop','-root','_NET_ACTIVE_WINDOW'], text=True)
        match = re.search('0x[1-9a-f][0-9a-f]*', prop)
        if match:
            name = subprocess.check_output(['xprop','-id',match[0],'WM_NAME'], text=True)
            if '"Path of Exile 2"' in name:
                return int(match[0], 16)
        time.sleep(.05)
    raise AssertionError('Synthetic shortcut target did not become active')
path=os.environ.get("OVEREXILE_KDE_HOST","target/kde-overlay/overexile-kde-host")
real_search=os.getenv("OVEREXILE_TEST_REAL_SEARCH")=="1"
log=(root/"host.log").open("w")
host=subprocess.Popen([path],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log,text=True,
                      env=dict(os.environ,WAYLAND_DEBUG="client"))
events=queue.Queue()
latest_snapshot=None
def reader():
    global latest_snapshot
    for line in host.stdout:
        event=json.loads(line)
        if real_search and event.get("kind")=="website":
            body=json.loads(event["body"])
            if body.get("type")=="snapshot":
                state=(body.get("mode"),body.get("tree"),body.get("viewport"))
                if state!=latest_snapshot:
                    latest_snapshot=state
                    print("HOTKEY real snapshot",state,flush=True)
        events.put(event)
threading.Thread(target=reader,daemon=True).start()

def send(cmd,**kwargs):
    host.stdin.write(json.dumps({"cmd":cmd,**kwargs})+"\n");host.stdin.flush()

def wait(pred,timeout=10):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        if host.poll() is not None:raise AssertionError(f"host exited {host.returncode}")
        try:e=events.get(timeout=.2)
        except queue.Empty:continue
        if pred(e):return e
    raise AssertionError("Expected hotkey event not delivered")

def dbus(method,*args,path="/kglobalaccel",interface="org.kde.KGlobalAccel"):
    result=subprocess.run(["gdbus","call","--session","--dest","org.kde.kglobalaccel",
                            "--object-path",path,"--method",interface+"."+method,*map(str,args)],
                            text=True,capture_output=True,timeout=5)
    assert result.returncode==0,result.stderr
    return result.stdout.strip()

# Qt::CTRL | Qt::Key_K. Read-only query of the *private* accelerator daemon.
key=0x04000000|0x4b

def binding():return dbus("getGlobalShortcutsByKey",key)

def registered(expected):
    end=time.monotonic()+3
    while time.monotonic()<end:
        bound="overexile-search" in binding()
        if bound is expected:return
        time.sleep(.05)
    raise AssertionError(f"Registration expected {expected}: {binding()}")

def status(value):
    event=wait(lambda e:e.get("kind")=="hotkey-status" and e.get("registered") is value)
    print("HOTKEY status",event,flush=True)
    return event

seq=0

def evaluate(script):
    global seq
    seq+=1;send("evaluate",id=seq,script=script)
    return wait(lambda e:e.get("kind")=="evaluation" and e.get("id")==seq)["value"]

panel={"x":0,"y":0,"width":900,"height":110}

def regions(mode="game"):
    send("regions",rects=[panel],visual_rects=[panel],mode=mode)


def site_snapshot(mode,tree=None,timeout=20,forward=True):
    def wanted(e):
        if e.get("kind")!="website":return False
        body=json.loads(e["body"])
        return body.get("type")=="snapshot" and body.get("mode")==mode and (tree is None or body.get("tree") is tree)
    body=json.loads(wait(wanted,timeout)["body"])
    if forward:send("regions",rects=body.get("rects",[]),visual_rects=body.get("panel_rects",body.get("rects",[])),mode=mode)
    return body

def invoke_search():
    component=dbus("getComponent","OverExile")
    match=re.search(r"(/component/[^' ,)]+)",component)
    assert match,component
    dbus("invokeShortcut","overexile-search",path=match.group(1),interface="org.kde.kglobalaccel.Component")
    wait(lambda e:e.get("kind")=="hotkey" and e.get("action")=="search")

def verify_real_search():
    # The ephemeral site profile may show the normal welcome dialog. Use
    # only its real UI to establish an empty test draft.
    site_snapshot("planner",True,40)
    # Wait for the new-profile prompt to mount after the tree shell.
    time.sleep(.7)
    did_start=evaluate("""(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Start an empty build');if(!b)return false;b.click();return true})()""")
    if did_start:
        end=time.monotonic()+9
        while time.monotonic()<end:
            if evaluate("""(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Cancel'&&e.getBoundingClientRect().width>0);if(!b)return false;b.click();return true})()"""):break
            time.sleep(.25)
    assert evaluate("window.__overexile.setMode('game')")
    try:site_snapshot("game",True,12)
    except AssertionError:
        # A slow fresh-profile welcome/Character dialog may mount after
        # the initial tree snapshot. Dismiss only the known test UI.
        print("HOTKEY startup modal diagnostic",evaluate("""(()=>({mode:document.documentElement.dataset.overexileMode,tab:document.querySelector('main.desk-work')?.dataset.deskTab,dialogs:[...document.querySelectorAll('[role=dialog]')].filter(e=>e.getBoundingClientRect().width>0).map(e=>e.getAttribute('aria-label')||e.textContent.slice(0,90)),buttons:[...document.querySelectorAll('button')].filter(e=>e.getBoundingClientRect().width>0&&['Start an empty build','Cancel'].includes(e.textContent.trim())).map(e=>e.textContent.trim())}))()"""),flush=True)
        evaluate("""(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Start an empty build'&&e.getBoundingClientRect().width>0);if(b)b.click();return true})()""")
        time.sleep(.5)
        evaluate("""(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Cancel'&&e.getBoundingClientRect().width>0);if(b)b.click();return true})()""")
        assert evaluate("window.__overexile.setMode('game')")
        site_snapshot("game",True,15)
    send("ready",ready=True)
    send("hotkey-enabled",enabled=True);status(True);registered(True)
    invoke_search()
    wait(lambda e:e.get("kind")=="focus" and e.get("native") is True)
    palette=site_snapshot("planner",True,8)
    assert len(palette["rects"])==1,palette["rects"]
    end=time.monotonic()+4
    active=None
    while time.monotonic()<end:
        active=evaluate("""(()=>({dialog:!!document.querySelector('[data-testid=desk-palette] [role=dialog][aria-modal=true][aria-label=Search]'),active:document.activeElement?.getAttribute('data-testid')}))()""")
        if active=={"dialog":True,"active":"desk-palette-input"}:break
        time.sleep(.1)
    assert active=={"dialog":True,"active":"desk-palette-input"},active
    print("HOTKEY real Solved Exile palette opened and native keyboard focus granted",active,flush=True)
    time.sleep(.2)
    invoke_search()
    assert evaluate("document.activeElement?.getAttribute('data-testid')")=="desk-palette-input"
    print("HOTKEY repeated native invocation retained real palette focus",flush=True)
    send("hotkey-enabled",enabled=False);status(False);registered(False)
    send("quit");wait(lambda e:e.get("kind")=="closed");host.wait(timeout=8)
    registered(False)
    assert host.returncode==0

try:
    # Allow the real page to load at its secure origin, but use a test-only
    # search callback to verify the native path without touching any build.
    script="""window.__nativeSearchCount=0;window.__overexile={openSearch(){
           window.__nativeSearchCount++;let input=document.getElementById('private-hotkey-search');
           if(!input){input=document.createElement('input');input.id='private-hotkey-search';
             input.style.cssText='position:fixed;top:10px;left:10px;z-index:2147483647;background:white';document.body.append(input);}
           input.focus();return true;}};"""
    if real_search:script="window.__overexileStartMode='planner';window.__overexileChannel='"+"b"*64+"';\n"+Path("assets/bridge.js").read_text()
    send("init",data_dir=str(root/"profile"),url="https://app.solvedexile.com/poe2",planner_only=False,script=script)
    send("configure",target_id=game_id(),x=0,y=0,width=int(os.environ["OE_HOTKEY_WIDTH"]),height=int(os.environ["OE_HOTKEY_HEIGHT"]))
    send("show",visible=True)
    wait(lambda e:e.get("kind")=="loaded",20)
    if real_search:
        verify_real_search()
        raise SystemExit(0)
    send("hotkey-enabled",enabled=True)
    time.sleep(.2);registered(False) # not ready or laid out
    send("ready",ready=True);regions()
    assert status(True).get("reason") is None
    registered(True)
    print("HOTKEY binding",binding(),flush=True)
    # Ask only the private KGlobalAccel daemon to invoke its own registered
    # action; no physical or simulated keys are sent to the user's desktop.
    invoke_search()
    wait(lambda e:e.get("kind")=="focus" and e.get("native") is True)
    time.sleep(.3)
    actual=evaluate("({count:window.__nativeSearchCount,id:document.activeElement?.id})")
    assert actual=={"count":1,"id":"private-hotkey-search"},actual
    print("HOTKEY actual callback focused search input",actual,flush=True)
    send("hotkey-enabled",enabled=False);status(False);registered(False)
    send("hotkey-enabled",enabled=True);status(True);registered(True)
    trace_offset=(root/"host.log").stat().st_size
    regions("collapsed");status(False);registered(False)
    time.sleep(.15)
    release_trace=(root/"host.log").read_bytes()[trace_offset:].decode(errors="replace")
    assert re.search(r"wl_keyboard#\d+\.leave\(",release_trace),"Collapsed focused layer retained the keyboard seat"
    print("HOTKEY collapsed focused layer released native keyboard",flush=True)
    regions();time.sleep(.2);registered(False) # requires fresh opt-in
    send("hotkey-enabled",enabled=True);status(True);registered(True)
    send("ready",ready=False);status(False);registered(False)
    send("ready",ready=True);time.sleep(.2);registered(False)
    send("hotkey-enabled",enabled=True);status(True);registered(True)
    invoke_search();wait(lambda e:e.get("kind")=="focus" and e.get("native") is True)
    trace_offset=(root/"host.log").stat().st_size
    send("show",visible=False);status(False);registered(False)
    time.sleep(.15)
    release_trace=(root/"host.log").read_bytes()[trace_offset:].decode(errors="replace")
    assert re.search(r"wl_keyboard#\d+\.leave\(",release_trace),"Hidden focused layer retained the keyboard seat"
    print("HOTKEY hidden focused layer released native keyboard",flush=True)
    send("show",visible=True);regions();time.sleep(.2);registered(False)
    send("hotkey-enabled",enabled=True);status(True);registered(True)
    send("hotkey-enabled",enabled=False);status(False);registered(False)
    # A pre-existing accelerator owned by a different application must
    # remain untouched; never steal or replace it.
    owner_path=Path(path).with_name("overexile-hotkey-test-owner")
    owner=subprocess.Popen([str(owner_path)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log,text=True)
    try:
        assert owner.stdout.readline().strip()=="ready","Foreign shortcut fixture failed"
        assert "foreign-ctrl-k" in binding()
        send("hotkey-enabled",enabled=True)
        rejected=wait(lambda e:e.get("kind")=="hotkey-status")
        assert rejected.get("registered") is False and rejected.get("reason"),rejected
        assert "foreign-ctrl-k" in binding() and "overexile-search" not in binding(),binding()
        print("HOTKEY conflict preserved existing foreign Ctrl+K",flush=True)
        send("hotkey-enabled",enabled=False);status(False)
    finally:
        owner.stdin.close();owner.wait(timeout=5)
    send("hotkey-enabled",enabled=True);status(True);registered(True)
    send("quit");wait(lambda e:e.get("kind")=="closed");host.wait(timeout=8)
    registered(False)
    assert host.returncode==0
    print("HOTKEY readiness/collapse/focus/hide/quit gating passed",flush=True)
finally:
    try:send("quit")
    except (BrokenPipeError,ValueError):pass
    try:host.stdin.close()
    except BrokenPipeError:pass
    try:host.wait(timeout=8)
    except subprocess.TimeoutExpired:host.kill();host.wait()
    game.terminate();game.wait(timeout=5)
    log.close()
