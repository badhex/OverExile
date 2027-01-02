"""Actual planner mode/alpha transitions in the private virtual KWin session."""
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import time
import tomllib

from PIL import Image, ImageStat

tmp = Path(os.environ["OE_TMP"])
events = queue.Queue()
log = (tmp / "host.log").open("w")
host = subprocess.Popen(
    [os.environ.get("OVEREXILE_KDE_HOST", "target/kde-overlay/overexile-kde-host")],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
    text=True, env=dict(os.environ, WAYLAND_DEBUG="client"),
)


def reader():
    for line in host.stdout:
        events.put(json.loads(line))


threading.Thread(target=reader, daemon=True).start()


def send(cmd, **kwargs):
    host.stdin.write(json.dumps({"cmd": cmd, **kwargs}) + "\n")
    host.stdin.flush()


def read_event(deadline):
    while time.monotonic() < deadline:
        if host.poll() is not None:
            raise AssertionError(f"KDE host exited {host.returncode}")
        try:
            return events.get(timeout=.3)
        except queue.Empty:
            continue
    raise TimeoutError


def wait_loaded(timeout=25):
    deadline = time.monotonic() + timeout
    reset = False
    while True:
        event = read_event(deadline)
        if event.get("kind") == "navigation":
            reset = True
        elif event.get("kind") == "loaded":
            return reset


sequence = 0


def evaluate(script):
    global sequence
    sequence += 1
    send("evaluate", id=sequence, script=script)
    deadline = time.monotonic() + 6
    while True:
        e = read_event(deadline)
        if e.get("kind") == "evaluation" and e.get("id") == sequence:
            return e.get("value")


def wait_snapshot(mode, tree=None, timeout=25, matches=None):
    deadline = time.monotonic() + timeout
    recent = None
    try:
        while True:
            e = read_event(deadline)
            if e.get("kind") != "website":
                continue
            body = json.loads(e["body"])
            if body.get("type") != "snapshot":
                continue
            recent = (body.get("mode"), body.get("tree"), body.get("viewport"))
            if body.get("mode") != mode or (tree is not None and body.get("tree") is not tree):
                continue
            if matches and not matches(body):
                continue
            send("regions", rects=body.get("rects", []),
                 visual_rects=body.get("panel_rects", body.get("rects", [])),
                 panel_opacities=body.get("panel_opacities", []), mode=body["mode"])
            print(f"SITE snapshot: {recent}; regions={len(body.get('rects', []))}", flush=True)
            return body
    except TimeoutError:
        print("SITE did not reach snapshot", mode, tree, "last", recent, flush=True)
        print("SITE DOM diagnostic", evaluate(r"""(() => ({
          path:location.pathname, mode:document.documentElement.dataset.overexileMode,
          header:!!document.querySelector('header:is([data-testid=desk-toolbar],.desk-toolbar)'),
          main:document.querySelector('header [data-desk-view][aria-selected=true]')?.dataset.deskView,
          pane:!!document.querySelector('#tabpanel-tree'),
          canvas:!!document.querySelector('canvas[data-tree-stage="passive"]')
        }))()"""), flush=True)
        raise AssertionError("The live planner did not establish its measured tree layout")


def screenshot(name):
    time.sleep(.8)
    path = tmp / f"{name}.png"
    result = subprocess.run(["spectacle", "-b", "-n", "-f", "-o", str(path)],
                            capture_output=True, timeout=8)
    if result.returncode != 0 or not path.exists():
        raise AssertionError(f"Virtual screenshot failed: {result.returncode}")
    return Image.open(path).convert("RGBA")


def click(label):
    checked = {"Planning": "true", "Actual allocation": "false"}[label]
    selector = f'button[role=switch][data-overexile-mode-switch][aria-checked="{checked}"]'
    result = evaluate(f"""(() => {{
        const button=document.querySelector({json.dumps(selector)});
        if (!button || !button.getBoundingClientRect().width) return false;
        button.click();return true;
    }})()""")
    assert result is True, f"Missing site control {label}"


def check_delayed_panel_changes():
    # Hold the renderer briefly while inventory, skills and finally the tree
    # are opened. An already-dispatched layout may finish, then only the
    # current screen should reach the bridge and become eligible to draw.
    commands = [{"cmd": "script", "script":
                 "(() => { const end = performance.now() + 200; while (performance.now() < end) {} })()"}]
    last = 25
    for context in range(1, last + 1):
        kind = "inventory" if context % 2 else "skills"
        anchor = .67 if kind == "inventory" else .34
        panel = None if context == last else {"kind": kind, "anchor": [anchor, .83], "edge": anchor}
        opening = 1 if panel is None else None
        script = f"window.__overexile?.setGamePanel({json.dumps(panel)},{context},{json.dumps(opening)})"
        commands.append({"cmd": "script", "latest": "game-panel", "script": script})
    host.stdin.write("".join(json.dumps(command) + "\n" for command in commands))
    host.stdin.flush()

    seen = set()
    deadline = time.monotonic() + 12
    while True:
        event = read_event(deadline)
        if event.get("kind") != "website":
            continue
        body = json.loads(event["body"])
        if body.get("type") != "snapshot" or not body.get("guide_context"):
            continue
        seen.add(body["guide_context"])
        if body["guide_context"] == last:
            assert body["mode"] == "game" and body["tree"] and not body.get("game_panel"), body["mode"]
            break
    assert seen <= {1, last}, f"Replayed obsolete panel layouts {sorted(seen)} before showing the tree"
    print(f"SITE delayed panel changes reached the current tree via contexts {sorted(seen)}", flush=True)


# Use the measured content viewport, away from floating controls/panels.
box = None


def central_alpha(image):
    global box
    if box is None:
        rect = evaluate("""(() => {const r=document.querySelector('main.desk-work').getBoundingClientRect();
          return {x:r.x,y:r.y,width:r.width,height:r.height}})()""")
        assert rect, "Missing main work area"
        # Mid/lower site tree should contain the real tree or be transparent.
        x, y, w, h = (rect[key] for key in ("x","y","width","height"))
        box = (round(x+w*.26), round(y+h*.28), round(x+w*.74), round(y+h*.80))
        assert box[2] > box[0] and box[3] > box[1]
    alpha = image.crop(box).getchannel("A")
    histogram = alpha.histogram()
    return (sum(histogram[10:]) / (alpha.width * alpha.height),
            sum(histogram[245:]) / (alpha.width * alpha.height))


def require_center(name, image, opaque):
    fraction, solid = central_alpha(image)
    print(f"SITE {name}: center nontransparent={fraction:.5f} opaque={solid:.5f} box={box}", flush=True)
    if opaque:
        assert solid > .85, "Full planner's actual center was not visible"
    else:
        assert fraction < .02, "Opaque website center survived Actual allocation transition"


def check_panel_opacity():
    def select(selector, mode):
        assert evaluate(f"""(() => {{
            const el=[...document.querySelectorAll({json.dumps(selector)})].find(e=>e.getClientRects().length);
            if (!el) return false;
            el.click();return true;
        }})()"""), selector
        wait_snapshot(mode, timeout=8)

    def open_settings():
        # Wait for the real, asynchronously loaded drawer rather than a
        # snapshot sent just as the previous planner tab was activated.
        assert evaluate("document.querySelector('[data-overexile-version]').click();true")
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            drawer = evaluate("""(() => {
              const sheet=document.querySelector('[data-testid=settings-sheet]');
              const options=sheet?.querySelector('[data-overexile-control]');
              return [sheet?.querySelector('nav [aria-current=page]')?.textContent,
                !!options?.getClientRects().length,!!options?.querySelector('#overexile-opacity-left')];
            })()""")
            if drawer == ['OverExile', True, True]:
                return
            time.sleep(.1)
        raise AssertionError(f"Version shortcut did not open OverExile in Settings: {drawer}")

    def panel_alpha(name):
        area = evaluate("""(() => {
            const r=document.getElementById('desk-side-pane').getBoundingClientRect();
            return [r.left+r.width*.25,r.top+r.height*.3,r.left+r.width*.75,r.top+r.height*.8].map(Math.round);
        })()""")
        image = screenshot(name)
        median = ImageStat.Stat(image.crop(tuple(area)).getchannel("A")).median[0]
        print(f"SITE {name}: median left panel alpha={median}", flush=True)
        require_center(name, image, opaque=name.startswith("config"))
        return median

    for percent, expected in [(50, 128), (0, 0), (100, 255)]:
        select('[aria-controls="tabpanel-config"]', "planner")
        open_settings()
        assert evaluate(f"""(() => {{
            const slider=document.getElementById('overexile-opacity-left');
            if (!slider) return false;
            slider.value={percent};slider.dispatchEvent(new Event('input',{{bubbles:true}}));return true;
        }})()""")
        wait_snapshot("planner", tree=False, timeout=8,
                      matches=lambda s: any(p["percent"] == percent for p in s.get("panel_opacities", []))
                                         if percent < 100 else not s.get("panel_opacities"))
        select('[data-testid="settings-sheet-close"]', "planner")
        config = panel_alpha(f"config-left-{percent}")
        select('[role="tab"][aria-controls="tabpanel-tree"]', "game")
        game = panel_alpha(f"game-left-{percent}")
        assert all(abs(alpha-expected) <= 2 for alpha in (config, game)), (percent, config, game)


    # Measure the composited alpha in the real site's panels. Adjacent
    # areas begin at different values, then each shifts ten percentage points.
    select('[aria-controls="tabpanel-config"]', "planner")
    open_settings()
    assert evaluate("""(() => {
        for (const [key,percent] of [['left',55],['right',74],['global',90]]) {
            const slider=document.getElementById('overexile-opacity-'+key);
            slider.value=String(percent);slider.dispatchEvent(new Event('input',{bubbles:true}));
        }
        return true;
    })()""")
    # The drawer covers the right panel until it has closed.
    select('[data-testid="settings-sheet-close"]', "planner")
    wait_snapshot("planner", tree=False, timeout=8, matches=lambda s:
                  {45,64,90}.issubset(p['percent'] for p in s.get('panel_opacities',[])))
    image=screenshot("config-global-90")
    for selector,percent in [('#desk-side-pane',45),('[data-testid="desk-right-pane"]',64),
                             ('[data-testid="config-full-view"]',90)]:
        area=evaluate(f"""(() => {{
            const r=document.querySelector({json.dumps(selector)}).getBoundingClientRect();
            return [r.x+r.width*.25,r.y+r.height*.2,r.x+r.width*.75,r.y+r.height*.6].map(Math.round);
        }})()""")
        alpha=ImageStat.Stat(image.crop(tuple(area)).getchannel("A")).median[0]
        assert abs(alpha-round(255*percent/100))<=2,(selector,percent,alpha)
    select('[role="tab"][aria-controls="tabpanel-tree"]', "game")
    click("Planning")
    wait_snapshot("planner", tree=True, timeout=8, matches=lambda s:
                  {45,64}.issubset(p['percent'] for p in s.get('panel_opacities',[])))
    require_center("planner-global-90", screenshot("planner-global-90"), opaque=True)
    click("Actual allocation")
    wait_snapshot("game", tree=True, timeout=8)
    assert evaluate("window.__overexile.resetOpacity();true")
    wait_snapshot("game", tree=True, timeout=8, matches=lambda s: not s.get("panel_opacities"))


def require_compact_sponsorship(snapshot, image):
    footer = evaluate("""(() => {
      const card = document.querySelector('.desk-foot > [data-testid="ad-slot-bottom-banner"]' +
        '[data-ad-phase="sponsorship"][data-ad-provider="none"] > ' +
        '[data-testid="ad-sponsorship-card-banner"][data-house-card]:only-child');
      if (!card) return null;
      const rect = e => { const r=e.getBoundingClientRect(); return [r.left,r.top,r.right,r.bottom]; };
      const actions=[...card.querySelectorAll('button,a[href]')].filter(e=>e.getClientRects().length);
      return {card:rect(card), shell:rect(card.parentElement), actions:actions.map(e=>{
        const [l,t,r,b]=rect(e),x=Math.floor((l+r)/2),y=Math.floor((t+b)/2);
        return [x,y,e.contains(document.elementFromPoint(x,y))];
      })};
    })()""")
    if footer is None:
        return
    left, top, right, bottom = footer["shell"]
    assert all(abs(a-b) <= 1 for a,b in zip(footer["shell"], footer["card"])), footer
    assert abs(bottom-image.height) <= 1, footer
    points = [(round((left+right)/2), int(top)-1, False)]
    if left >= 1 and right+1 < image.width:
        points.extend([(int(left)-1, int((top+bottom)/2), False),
                       (int(right)+1, int((top+bottom)/2), False)])
    for x, y, reachable in footer["actions"]:
        assert reachable, footer
        points.append((x, y, True))
    for x, y, claimed in points:
        assert (image.getpixel((x,y))[3] > 0) == claimed, (x,y,"footer pixels",claimed)
        for field in ("rects", "panel_rects"):
            covered = any(r["x"] <= x < r["x"]+r["width"] and r["y"] <= y < r["y"]+r["height"]
                          for r in snapshot[field])
            assert covered == claimed, (x,y,field,claimed)
    print(f"SITE measured sponsorship footer {footer}", flush=True)


try:
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    script = ("window.__overexileStartMode='planner';"
              f"window.__overexileVersion={json.dumps(version)};"
              "window.__overexileChannel='" + "b"*64 + "';\n"
              + Path("assets/bridge.js").read_text())
    send("init", data_dir=str(tmp / "profile"), url="https://app.solvedexile.com/poe2",
         script=script, planner_only=False)
    send("configure", x=0, y=0, width=2560, height=1440)
    send("show", visible=True)
    wait_loaded()
    wait_snapshot("planner", tree=True)
    send("ready", ready=True)
    # A new isolated profile presents the site's normal welcome modal.
    # Start a test-only empty draft through its own UI; never touch a user's
    # profile, account, or saved builds.
    did_start = evaluate("""(() => {
      const button=[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Start an empty build');
      if (!button) return false;
      button.click();return true;
    })()""")
    if did_start:
        print("SITE dismissed new-profile welcome using Start an empty build", flush=True)
        expires = time.monotonic()+10
        while time.monotonic() < expires:
            visible = evaluate("""[...document.querySelectorAll('button')].some(b=>
              b.textContent.trim()==='Start an empty build' && b.getBoundingClientRect().width>0)""")
            if not visible:
                break
            time.sleep(.25)
        assert not visible, "Welcome modal stayed visible"
        # The empty-build action opens a second Character setup dialog.
        # Closing it with Cancel keeps the untouched default test draft.
        expires=time.monotonic()+5
        while time.monotonic()<expires:
            closed=evaluate("""(() => {
              const button=[...document.querySelectorAll('button')].find(b=>
                b.textContent.trim()==='Cancel' && b.getBoundingClientRect().width>0);
              if (!button) return false;
              button.click();return true;
            })()""")
            if closed: break
            time.sleep(.2)
        if closed:
            print("SITE closed empty-draft Character dialog", flush=True)
        wait_snapshot("planner", tree=True, timeout=10)
    require_center("full-planner", screenshot("site-full"), opaque=True)

    click("Actual allocation")
    game_snapshot = wait_snapshot("game", tree=True, timeout=8)
    check_delayed_panel_changes()
    game = screenshot("site-game")
    require_compact_sponsorship(game_snapshot, game)
    if os.getenv("OE_DIAGNOSE_ALPHA"):
        print("SITE computed canvas/center layers:", evaluate(r"""(() => {
          const sample=e=>{const s=getComputedStyle(e),r=e.getBoundingClientRect();return {
            tag:e.tagName, id:e.id, classes:String(e.className).slice(0,200),
            rect:[r.x,r.y,r.width,r.height], visibility:s.visibility,opacity:s.opacity,
            display:s.display,background:s.backgroundColor,position:s.position
          }};
          return {mode:document.documentElement.dataset.overexileMode,
            canvases:[...document.querySelectorAll('canvas')].map(sample),
            atCenter:document.elementsFromPoint(innerWidth/2,innerHeight/2).slice(0,12).map(sample),
            ancestors:[...document.querySelectorAll('html,body,[data-build-root],.desk-shell,.desk-panes,main.desk-work,#tabpanel-tree')].map(sample)};
        })()"""), flush=True)
        # Change one composited property at a time in this isolated test
        # document, preserving the actual site's geometry.
        evaluate("""(()=>{document.querySelector('canvas[data-tree-stage="passive"]')
           .style.setProperty('opacity','0','important');return true})()""")
        probe = screenshot("site-game-canvas-opacity")
        print("SITE diagnostic canvas opacity 0:", central_alpha(probe), flush=True)
        evaluate("""(()=>{document.querySelector('canvas[data-tree-stage="passive"]')
           .style.removeProperty('opacity');return true})()""")
        send("ready", ready=False)
        probe=screenshot("site-game-host-hidden")
        print("SITE diagnostic html opacity 0:", central_alpha(probe), flush=True)
        send("ready", ready=True)
        probe=screenshot("site-game-host-restored")
        print("SITE diagnostic html restored:", central_alpha(probe), flush=True)
        evaluate("""(()=>{document.documentElement.style.setProperty('transform','translateZ(0)','important');return true})()""")
        probe=screenshot("site-game-root-layer")
        print("SITE diagnostic root compositing layer:", central_alpha(probe), flush=True)
        evaluate("""(()=>{document.documentElement.style.removeProperty('transform');return true})()""")
    require_center("actual-allocation", game, opaque=False)
    # A transparent center alone can hide a broken capture. In WebGL mode the
    # upper canvas may be empty after returning from the visible planner.
    deadline = time.monotonic() + 8
    while not evaluate("""(() => {
      const frame=window.__overexile.captureTree(960);
      return !!frame?.data_url && (!document.querySelector('#tabpanel-tree canvas[data-tree-gl-overlay="1"]') ||
        frame.planner_targets?.length >= 12);
    })()"""):
        if time.monotonic() >= deadline:
            raise AssertionError("The hidden passive tree did not provide a usable frame")
        time.sleep(.25)
    print("SITE captured the hidden tree after returning from Planner", flush=True)
    check_panel_opacity()

    evaluate("window.__overexile.setMode('collapsed')")
    snapshot = wait_snapshot("collapsed", timeout=8)
    assert len(snapshot["rects"]) == 1, snapshot["rects"]
    hidden = screenshot("site-collapsed")
    alpha = hidden.getchannel("A")
    # The small control's drop shadow extends a few pixels outside its rect.
    rect = snapshot["rects"][0]
    allowed = (max(0,round(rect["x"]-12)),max(0,round(rect["y"]-12)),
               min(alpha.width,round(rect["x"]+rect["width"]+12)),
               min(alpha.height,round(rect["y"]+rect["height"]+12)))
    alpha.paste(0, allowed)
    leftovers = sum(alpha.histogram()[10:])
    print(f"SITE collapsed: nontransparent pixels outside Show button={leftovers}", flush=True)
    assert leftovers < 50, "Collapsed site left stale visible pixels outside Show button"

    assert evaluate("(()=>{document.querySelector('[data-overexile-restore]').click();return true})()")
    wait_snapshot("game", tree=True, timeout=8)
    require_center("restored-actual", screenshot("site-restored"), opaque=False)

    # Planning reveals the complete website, including its real tree and
    # dialogs. Closing a dialog must preserve that explicit preference.
    click("Planning")
    planning = wait_snapshot("planner", tree=True, timeout=8)
    w, h = planning["viewport"]
    assert planning["rects"] == planning["panel_rects"] == [{"x": 0, "y": 0, "width": w, "height": h}]
    require_center("planning", screenshot("site-planning"), opaque=True)
    def build_action(action):
        evaluate("document.querySelector('[data-testid=desk-build-menu-button]').click()")
        deadline = time.monotonic() + 5
        while not evaluate(f"""(() => {{
            const button = document.querySelector('[data-testid="{action}"]');
            if (!button?.getClientRects().length || button.disabled) return false;
            button.click();return true;
        }})()"""):
            if time.monotonic() > deadline:
                raise AssertionError(f"Missing build menu action {action}")
            time.sleep(.1)

    build_action("desk-edit-character")
    wait_snapshot("planner", tree=True, timeout=8)
    require_center("planning-dialog", screenshot("site-dialog"), opaque=True)
    cancelled = evaluate("""(() => {
      const b=[...document.querySelectorAll('button')].find(button=>
        button.textContent.trim()==='Cancel' && button.getBoundingClientRect().width>0);
      if (!b) return false;
      b.click();return true;
    })()""")
    assert cancelled, "Missing Character dialog Cancel button"
    wait_snapshot("planner", tree=True, timeout=8)
    require_center("closed-dialog-planning", screenshot("site-dialog-closed"), opaque=True)

    def site_tab(name):
        selector = f'header:is([data-testid=desk-toolbar],.desk-toolbar) button[role="tab"][data-desk-view="{name}"]'
        assert evaluate("""(() => {
            const b=document.querySelector("""+json.dumps(selector)+""");
            if(!b||b.disabled||!b.getBoundingClientRect().width)return false;
            b.click();return true;
        })()"""), f"Actual {name} tab unavailable"

    site_tab("items")
    wait_snapshot("planner", tree=False, timeout=8)
    site_tab("tree")
    wait_snapshot("planner", tree=True, timeout=8)
    require_center("planning-return-to-tree", screenshot("site-full-again"), opaque=True)
    site_tab("items")
    wait_snapshot("planner", tree=False, timeout=8)
    click("Actual allocation")
    wait_snapshot("game", tree=True, timeout=8)
    require_center("actual-allocation-again", screenshot("site-game-again"), opaque=False)

    # The real New build dialog must be visible in Actual allocation.
    build_action("desk-new-build-button")
    wait_snapshot("planner", tree=True, timeout=8)
    require_center("new-build-picker", screenshot("site-new-build"), opaque=True)
    assert evaluate("(()=>{const b=document.querySelector('[data-testid=class-option-Witch]');if(!b)return false;b.click();return true})()")
    assert evaluate("(()=>{const b=document.querySelector('[data-testid=new-build-create]');if(!b||b.disabled)return false;b.click();return true})()")
    wait_snapshot("game", tree=True, timeout=8)
    require_center("new-draft-actual", screenshot("site-new-draft"), opaque=False)

    # Signed-in build creation can replace the document. Reproduce the
    # navigation/readiness race without an account or a user's build:
    # a valid previous-document layout arrives after navigation starts,
    # before the next document installs its own startup-opacity gate.
    click("Planning")
    previous = wait_snapshot("planner", tree=True, timeout=8)
    send("script", script="location.reload()")
    deadline = time.monotonic() + 10
    while read_event(deadline).get("kind") != "navigation":
        pass
    send("ready", ready=True)
    send("regions", rects=previous["rects"], visual_rects=previous["panel_rects"], mode="planner")
    assert wait_loaded(), "Completed document load did not revoke stale readiness"
    pending = screenshot("site-navigation-pending")
    assert pending.getchannel("A").getbbox() is None, "Old document's full crop covered the game"
    wait_snapshot("planner", tree=True, timeout=12)
    send("ready", ready=True)
    assert evaluate("getComputedStyle(document.documentElement).opacity === '1' && !document.querySelector('[data-overexile-host-loading]')"), \
        "The new document retained its startup opacity gate"
    require_center("reloaded-planner", screenshot("site-reloaded"), opaque=True)
    click("Actual allocation")
    wait_snapshot("game", tree=True, timeout=8)
    require_center("reloaded-actual", screenshot("site-reloaded-actual"), opaque=False)
    # A fragment link does not replace the document, so there must not be
    # a new loading gate that waits forever for a non-existent load event.
    assert evaluate("(()=>{location.hash='overexile-fixture';return true})()")
    fragment = screenshot("site-fragment-navigation")
    assert evaluate("getComputedStyle(document.documentElement).opacity === '1'")
    assert fragment.getchannel("A").getbbox() is not None, "Fragment link hid the live panels"
    print("SITE actual live planner transitions passed", flush=True)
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
