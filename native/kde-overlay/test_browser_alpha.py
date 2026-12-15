"""Visual alpha regression, run only inside a private virtual KWin session."""
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import time

from PIL import Image

tmp = Path(os.environ["OE_TMP"])
log = (tmp / "host.log").open("w")
host = subprocess.Popen(
    [os.environ.get("OVEREXILE_KDE_HOST", "target/kde-overlay/overexile-kde-host")],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True,
    env=dict(os.environ, WAYLAND_DEBUG="client"),
)
events = queue.Queue()


def read_events():
    for line in host.stdout:
        events.put(json.loads(line))


threading.Thread(target=read_events, daemon=True).start()


def send(cmd, **args):
    host.stdin.write(json.dumps({"cmd": cmd, **args}) + "\n")
    host.stdin.flush()


def wait_for(predicate, timeout=15):
    expires = time.monotonic() + timeout
    while time.monotonic() < expires:
        if host.poll() is not None:
            raise AssertionError(f"Host exited {host.returncode}")
        try:
            event = events.get(timeout=.2)
        except queue.Empty:
            continue
        if predicate(event):
            return event
    raise AssertionError("Expected native event did not arrive")


sequence = 0


def evaluate(script):
    global sequence
    sequence += 1
    send("evaluate", id=sequence, script=script)
    return wait_for(lambda e: e.get("kind") == "evaluation" and e.get("id") == sequence)["value"]


def screenshot(name):
    """Use the compositor itself, not Chromium's internal screenshot API."""
    time.sleep(.6)
    path = tmp / f"{name}.png"
    result = subprocess.run(
        ["spectacle", "-b", "-n", "-f", "-o", str(path)],
        capture_output=True, timeout=8,
    )
    if result.returncode != 0 or not path.exists():
        raise AssertionError(f"Virtual screenshot failed: {result.returncode}")
    image = Image.open(path).convert("RGBA")
    assert image.size == (900, 600), image.size
    samples = {key: image.getpixel(point) for key, point in {
        "center": (450, 300),
        "old_skeleton": (450, 170),
        "left": (100, 300),
        "show": (820, 45),
    }.items()}
    print(f"ALPHA {name}: {samples}", flush=True)
    return samples


def opaque(color, rgba):
    return rgba[3] > 245 and all(abs(a-b) < 8 for a,b in zip(color, rgba[:3]))


def clear(rgba):
    return rgba[3] < 5


try:
    send("init", data_dir=str(tmp / "profile"), url="https://app.solvedexile.com/poe2",
         script="", planner_only=False)
    send("configure", x=0, y=0, width=900, height=600)
    send("show", visible=True)
    wait_for(lambda e: e.get("kind") == "loaded", timeout=20)
    result = evaluate(r"""(() => {
      // The real website is loaded at its secure origin. This temporary DOM
      // fixture in the isolated profile exercises the same WebEngine paint
      // transitions without depending on a user build or modifying storage.
      const s=document.createElement('style');
      s.textContent=`
        html, body { background:transparent!important; margin:0!important; overflow:hidden!important; }
        body > :not(#native-alpha-fixture) { display:none!important }
        #native-alpha-fixture { position:fixed!important; inset:0!important; z-index:2147483647!important; }
        #native-alpha-fixture > div { position:absolute!important; }
      `;
      document.head.appendChild(s);
      const root=document.createElement('div');
      root.id='native-alpha-fixture';
      root.style.background='rgb(216,30,45)';
      const pane=document.createElement('div');
      pane.id='native-alpha-pane';
      pane.style.cssText='left:0;top:0;width:220px;height:100%;background:rgb(29,70,210)';
      const skeleton=document.createElement('div');
      skeleton.id='native-alpha-skeleton';
      skeleton.style.cssText='left:280px;top:160px;width:350px;height:20px;background:rgb(90,100,110)';
      const show=document.createElement('div');
      show.id='native-alpha-show';
      show.style.cssText='right:10px;top:20px;width:120px;height:50px;background:rgb(240,210,30)';
      root.append(pane,skeleton,show);
      document.body.append(root);
      return {width:innerWidth,height:innerHeight,center:getComputedStyle(root).backgroundColor};
    })()""")
    assert result and result["width"] == 900 and result["height"] == 600, result
    send("ready", ready=True)
    send("regions", rects=[{"x":0,"y":0,"width":900,"height":600}])
    first = screenshot("opaque")
    assert opaque((216,30,45), first["center"]), "Opaque phase did not render the fixture"
    assert opaque((90,100,110), first["old_skeleton"]), "Skeleton fixture not visible"
    send("show",visible=False)
    screenshot("opaque-logical-hidden")
    assert Image.open(tmp/"opaque-logical-hidden.png").convert("RGBA").getchannel("A").getbbox() is None, \
        "Mapped hide retained opaque planner pixels"
    send("show",visible=True)
    send("regions",rects=[{"x":0,"y":0,"width":900,"height":600}])
    assert opaque((216,30,45),screenshot("opaque-logical-restored")["center"])

    result = evaluate(r"""(() => {
      const root=document.getElementById('native-alpha-fixture');
      root.style.background='transparent';
      document.getElementById('native-alpha-skeleton').remove();
      return {center:getComputedStyle(root).backgroundColor,
              removed:!document.getElementById('native-alpha-skeleton')};
    })()""")
    assert result == {"center":"rgba(0, 0, 0, 0)", "removed":True}, result
    # Planning receives center clicks, but its visual rectangles exclude the
    # center. The browser texture is clipped independently of the input mask.
    send("regions", rects=[{"x":0,"y":0,"width":900,"height":600}],
         visual_rects=[{"x":0,"y":0,"width":220,"height":600},
                       {"x":770,"y":20,"width":120,"height":50}], mode="planning")
    transparent = screenshot("transparent")
    assert clear(transparent["center"]), "Old opaque planner pixels survived transparency transition"
    assert clear(transparent["old_skeleton"]), "Old skeleton pixels survived transparency transition"
    assert opaque((29,70,210), transparent["left"]), "Left panel disappeared"
    assert opaque((240,210,30), transparent["show"]), "Show control disappeared"

    # A tooltip can extend beyond a toolbar's input rectangle. The visual
    # crop must expose its entire box and remove all of it on hover-out.
    panels = [{"x":0,"y":0,"width":220,"height":600},
              {"x":770,"y":20,"width":120,"height":50}]
    tooltip = {"x":350,"y":260,"width":200,"height":80}
    assert evaluate("""(() => {
      const tip=document.createElement('div');tip.id='native-alpha-tooltip';
      tip.style.cssText='left:350px;top:260px;width:200px;height:80px;background:rgb(30,180,110);pointer-events:none';
      document.getElementById('native-alpha-fixture').append(tip);return true;
    })()""") is True
    send("regions", rects=panels, visual_rects=panels+[tooltip], mode="game")
    screenshot("tooltip-shown")
    shown = Image.open(tmp/"tooltip-shown.png").convert("RGBA")
    assert all(opaque((30,180,110), shown.getpixel(p)) for p in [(351,261),(548,338),(450,300)])
    assert clear(shown.getpixel((450,340))), "Tooltip crop exposed unrelated pixels"
    assert evaluate("(()=>{document.getElementById('native-alpha-tooltip').remove();return true})()") is True
    send("regions", rects=panels, visual_rects=panels, mode="game")
    assert clear(screenshot("tooltip-hidden")["center"]), "Tooltip pixels survived hover-out"

    # A game tooltip can overlap an opaque guide control and the independently
    # drawn translucent frame in the same capture. Move it, then close it.
    guide = dict(rects=[panels[0]], visual_rects=[panels[0]], mode='guide',
                 guide_frame={'x':100,'y':100,'width':400,'height':300})
    send('regions', **guide, guide_cutouts=[{'x':120,'y':150,'width':220,'height':100}])
    screenshot('guide-tooltip')
    guided = Image.open(tmp/'guide-tooltip.png').convert('RGBA')
    assert all(clear(guided.getpixel(p)) for p in [(121,151),(219,249),(300,200)])
    assert opaque((29,70,210), guided.getpixel((118,200))) and 110 < guided.getpixel((342,200))[3] < 165
    send('regions', **guide, guide_cutouts=[{'x':280,'y':200,'width':160,'height':80}])
    screenshot('guide-tooltip-moved')
    moved = Image.open(tmp/'guide-tooltip-moved.png').convert('RGBA')
    assert opaque((29,70,210), moved.getpixel((150,200))) and clear(moved.getpixel((360,240)))
    send('regions', **guide)
    screenshot('guide-tooltip-closed')
    assert 110 < Image.open(tmp/'guide-tooltip-closed.png').convert('RGBA').getpixel((360,240))[3] < 165
    send('regions', **guide, guide_colors=[[238, 246, 255], [120, 24, 40]])
    screenshot('guide-light-theme')
    light = Image.open(tmp/'guide-light-theme.png').convert('RGBA')
    for point, wanted in [((360,240), (238,246,255)), ((499,240), (120,24,40))]:
        pixel = light.getpixel(point)
        assert 130 < pixel[3] < 151 and all(abs(a-b)<4 for a,b in zip(pixel,wanted)), (point, pixel, wanted)

    result = evaluate("(()=>{document.getElementById('native-alpha-pane').remove();return true})()")
    assert result is True
    send("regions", rects=[{"x":770,"y":20,"width":120,"height":50}],
         visual_rects=[{"x":770,"y":20,"width":120,"height":50}], mode="collapsed")
    collapsed = screenshot("collapsed")
    assert clear(collapsed["left"]), "Old left panel pixels survived collapse"
    assert clear(collapsed["center"]) and clear(collapsed["old_skeleton"])
    assert opaque((240,210,30), collapsed["show"]), "Show-only control not visible"

    send("ready", ready=False)
    hidden = screenshot("not-ready")
    assert all(clear(pixel) for pixel in hidden.values()), "Readiness opacity left stale pixels"
    send("ready", ready=True)
    restored = screenshot("restored")
    assert clear(restored["left"]) and clear(restored["center"])
    assert opaque((240,210,30), restored["show"])
    send("show", visible=False)
    logically_hidden = screenshot("logical-hidden")
    hidden_alpha=Image.open(tmp/"logical-hidden.png").convert("RGBA").getchannel("A")
    assert hidden_alpha.getbbox() is None,"Mapped logical hide left visible pixels"
    send("show", visible=True)
    send("regions",rects=[{"x":770,"y":20,"width":120,"height":50}],
         visual_rects=[{"x":770,"y":20,"width":120,"height":50}],mode="collapsed")
    logically_restored=screenshot("logical-restored")
    assert clear(logically_restored["center"]) and clear(logically_restored["left"])
    assert opaque((240,210,30),logically_restored["show"])
    print("ALPHA all compositor transitions including mapped logical hide passed", flush=True)
finally:
    try:
        send("quit")
    except BrokenPipeError:
        pass
    host.stdin.close()
    try:
        host.wait(timeout=8)
    except subprocess.TimeoutExpired:
        host.kill()
        host.wait()
    log.close()
