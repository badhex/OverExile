"""Real-site Items→Tree regression in an isolated virtual KWin session.

Optional OVEREXILE_TEST_SITE_SEED is an already-exported allowlisted local
build fixture. Never read or alter a user's browser profile here.
"""
import json
import math
import os
from pathlib import Path
import queue
import subprocess
import threading
import time

from PIL import Image, ImageDraw

tmp=Path(os.environ["OE_TMP"])
assert tmp.name.startswith("overexile-alpha-test.")
assert os.environ.get("WAYLAND_DISPLAY")=="overexile-alpha-test"
assert Path(os.environ["XDG_RUNTIME_DIR"]).parent==tmp
assert not os.environ.get("DISPLAY")
size=(2560,1440)
channel="b"*64
seed_path=os.environ.get("OVEREXILE_TEST_SITE_SEED")
startup="window.__overexileStartMode='game';window.__overexileChannel="+json.dumps(channel)+";\n"
if seed_path:
    seed=json.loads(Path(seed_path).read_text())
    allowed={"solved_exile_poe2_builds_v1","solved_exile_poe2_active_build","solved_exile_poe2_build_folders_v1",
             "solved_exile_poe2_active_tab","se:game","se:firstRunPromptDone","se_save_local_chosen","se:ws:layouts"}
    assert set(seed)<=allowed
    initial=json.loads(seed["solved_exile_poe2_active_build"])["id"]
    startup+="for(const [k,v] of Object.entries("+json.dumps(seed)+"))localStorage.setItem(k,v);"
    startup+="window.__overexileInitialBuild="+json.dumps(initial)+";\n"
startup+=Path(os.environ.get("OVEREXILE_TEST_BRIDGE","assets/bridge.js")).read_text()
log=(tmp/"host.log").open("w")
host=subprocess.Popen([os.environ.get("OVEREXILE_KDE_HOST","target/kde-overlay/overexile-kde-host")],
    stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log,text=True,
    env=dict(os.environ,WAYLAND_DEBUG="client"))
events=queue.Queue()
lock=threading.Lock()
latest=None
last_layout=None
document_loaded=threading.Event()

def send(cmd,**args):
    with lock:
        host.stdin.write(json.dumps({"cmd":cmd,**args})+"\n")
        host.stdin.flush()

def reader():
    global latest,last_layout
    for line in host.stdout:
        event=json.loads(line)
        if event.get("kind")=="navigation":
            latest=None
            last_layout=None
            document_loaded.clear()
        elif event.get("kind")=="loaded":
            document_loaded.set()
        if event.get("kind")=="website":
            body=json.loads(event["body"])
            if body.get("type")=="snapshot" and body.get("channel")==channel and body.get("viewport")==list(size):
                latest=body
                layout=(body.get("rects",[]),body.get("panel_rects",[]),body.get("mode"))
                if layout!=last_layout:
                    # As in the Rust host, forward every distinct measured
                    # layout, not just the final snapshot used by the test.
                    try:send("regions",rects=layout[0],visual_rects=layout[1],mode=layout[2])
                    except (BrokenPipeError,ValueError):return
                    last_layout=layout
        events.put(event)
threading.Thread(target=reader,daemon=True).start()

def wait_snap(mode,tree,timeout=25):
    deadline=time.monotonic()+timeout
    while time.monotonic()<deadline:
        if host.poll() is not None:raise AssertionError(f"host exit {host.returncode}")
        body=latest
        if document_loaded.is_set() and body and body.get("mode")==mode and body.get("tree") is tree and (not seed_path or (body.get("build") or {}).get("nodes")):
            return body
        time.sleep(.1)
    recent=latest or {}
    raise AssertionError(f"Mode timeout expected {mode}/{tree}: actual {recent.get('mode')}/{recent.get('tree')}")

sequence=0

def evaluate(script):
    global sequence
    sequence+=1
    send("evaluate",id=sequence,script=script)
    deadline=time.monotonic()+8
    while time.monotonic()<deadline:
        try:e=events.get(timeout=.2)
        except queue.Empty:continue
        if e.get("kind")=="evaluation" and e.get("id")==sequence:return e.get("value")
    raise AssertionError("Browser evaluation timed out")

def tab(name):
    assert evaluate("""(() => {
      const header=document.querySelector('header:is([data-testid=desk-toolbar],.desk-toolbar)');
      const candidates=[...header.querySelectorAll('button,a,[role=tab]')];
      const element=candidates.find(e=>e.textContent.trim()==="""+json.dumps(name)+""" && e.getBoundingClientRect().width>0);
      if(!element)return false;element.click();return true;
    })()"""),f"Actual {name} tab unavailable"

def shot(name):
    time.sleep(.7)
    path=tmp/(name+".png")
    result=subprocess.run(["spectacle","-b","-n","-f","-o",str(path)],capture_output=True,timeout=8)
    assert result.returncode==0 and path.exists(),"Virtual screenshot failed"
    return Image.open(path).convert("RGBA")

def paint_rects(mask,rects,value):
    draw=ImageDraw.Draw(mask)
    for r in rects:
        x=max(0,math.floor(r["x"]));y=max(0,math.floor(r["y"]))
        right=min(mask.width,math.ceil(r["x"]+r["width"]));bottom=min(mask.height,math.ceil(r["y"]+r["height"]))
        if right>x and bottom>y:draw.rectangle((x,y,right-1,bottom-1),fill=value)

def outside_alpha(label,image,snapshot):
    alpha=image.getchannel("A")
    paint_rects(alpha,snapshot.get("panel_rects",[]),0)
    count=sum(alpha.histogram()[10:]);bbox=alpha.getbbox()
    alpha.save(tmp/(label+"-outside-alpha.png"))
    print(f"SITE {label} outside visual alpha>9: {count}, bbox={bbox}, rects={snapshot.get('panel_rects')}",flush=True)
    return count

try:
    send("init",data_dir=str(tmp/"profile"),url="https://app.solvedexile.com/poe2",script=startup,planner_only=False)
    send("configure",x=0,y=0,width=size[0],height=size[1])
    send("show",visible=True)
    if not seed_path:
        # Fresh profiles may show a welcome modal before tree mode exists.
        deadline=time.monotonic()+20
        while time.monotonic()<deadline:
            if latest and latest.get("tree"):break
            time.sleep(.15)
        started=evaluate("""(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Start an empty build');if(!b)return false;b.click();return true})()""")
        if started:
            end=time.monotonic()+7
            while time.monotonic()<end:
                cancelled=evaluate("""(()=>{const b=[...document.querySelectorAll('button')].find(e=>e.textContent.trim()==='Cancel'&&e.getBoundingClientRect().width>0);if(!b)return false;b.click();return true})()""")
                if cancelled:break
                time.sleep(.2)
    game=wait_snap("game",True,40)
    send("ready",ready=True)
    initial=shot("items-initial-tree")
    initial_tree=latest
    assert outside_alpha("initial-tree",initial,initial_tree)<100,"Initial Tree outside visual region was not transparent"
    for turn in range(3):
        tab("Items")
        wait_snap("planner",False,12)
        items=shot(f"items-tab-{turn}")
        assert evaluate("document.querySelector('main.desk-work')?.dataset.deskTab")=="items","Actual Items tab not active"
        centre=items.crop((860,260,1820,1150)).getchannel("A")
        assert sum(centre.histogram()[245:])>.85*centre.width*centre.height,"Items full-planner content not visible"
        tab("Tree")
        game=wait_snap("game",True,12)
        tree=shot(f"items-return-tree-{turn}")
        status=evaluate(r"""(() => ({mode:document.documentElement.getAttribute('data-overexile-mode'),tab:document.querySelector('main.desk-work')?.dataset.deskTab,items:[...document.querySelectorAll('#tabpanel-items,[data-se-tab-region]')].map(e=>({id:e.id,rect:e.getBoundingClientRect().toJSON(),vis:getComputedStyle(e).visibility,disp:getComputedStyle(e).display,opacity:getComputedStyle(e).opacity})),tree:getComputedStyle(document.querySelector('canvas[data-tree-stage=passive]')).visibility}))()""")
        print(f"SITE post-Items DOM turn={turn}: {json.dumps(status)}",flush=True)
        assert status["mode"]=="game" and status["tab"]=="tree" and status["tree"]=="hidden"
        assert outside_alpha(f"return-tree-{turn}",tree,latest)<100,"Items pixels survived outside current native visual union"
        # The same Tree layout must return after switching tabs. Checking
        # only against a new snapshot would hide bugs where the bridge
        # wrongly authenticates the now-inactive Items containers as crops.
        assert outside_alpha(f"return-tree-expected-{turn}",tree,initial_tree)<100, \
            "Inactive Items pixels survived in the restored Tree content"
        # The same error must not retain transparent-but-clickable Items
        # regions which would block game input underneath.
        extra_input=Image.new("L",size,0)
        paint_rects(extra_input,latest.get("rects",[]),255)
        paint_rects(extra_input,initial_tree.get("rects",[]),0)
        assert extra_input.getbbox() is None,"Inactive Items retained game-blocking input regions"
    print("SITE Items→Tree whole visual union regression passed",flush=True)
finally:
    try:send("quit")
    except (BrokenPipeError,ValueError):pass
    with lock:host.stdin.close()
    try:host.wait(timeout=8)
    except subprocess.TimeoutExpired:host.kill();host.wait()
    log.close()
