"""Compare the actual compositor's full/cropped WebEngine pixels at native DPR."""
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import time

from PIL import Image, ImageChops, ImageStat

tmp = Path(os.environ["OE_TMP"])
width = int(os.environ["OE_TEST_WIDTH"])
height = int(os.environ["OE_TEST_HEIGHT"])
requested_scale = float(os.environ.get("OE_TEST_SCALE", "1"))
host_path = os.environ.get("OVEREXILE_KDE_HOST", "target/kde-overlay/overexile-kde-host")
events = queue.Queue()

def run(path, prefix, test_crop):
    log = (tmp / f"{prefix}-host.log").open("w")
    # Force the Qt client's DPR in the private compositor. KWin's virtual
    # output scale option alone changes screenshot dimensions but does not
    # reliably advertise the corresponding wl_output scale to Qt clients.
    host = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=log, text=True,
                            env=dict(os.environ, QT_SCALE_FACTOR=str(requested_scale)))
    def read():
        for line in host.stdout:
            events.put(json.loads(line))
    threading.Thread(target=read, daemon=True).start()
    def send(cmd, **args):
        host.stdin.write(json.dumps({"cmd": cmd, **args}) + "\n")
        host.stdin.flush()
    def wait(predicate, timeout=15):
        end = time.monotonic()+timeout
        while time.monotonic()<end:
            if host.poll() is not None:
                raise AssertionError(f"Native helper exited {host.returncode}")
            try: e=events.get(timeout=.2)
            except queue.Empty: continue
            if predicate(e): return e
        raise AssertionError("Native event timed out")
    def capture(name):
        time.sleep(.55)
        output=tmp/f"{name}.png"
        result=subprocess.run(["spectacle","-b","-n","-f","-o",str(output)],
                              capture_output=True,timeout=8)
        assert result.returncode==0 and output.exists(), result.stderr[-1000:]
        return Image.open(output).convert("RGBA")
    try:
        profile=tmp/f"{prefix}-profile"
        send("init",data_dir=str(profile),url="https://app.solvedexile.com/poe2",
             script="",planner_only=False)
        send("configure",x=0,y=0,width=width,height=height)
        send("show",visible=True)
        wait(lambda e:e.get("kind")=="loaded",timeout=20)
        send("evaluate",id=1,script=r"""(() => {
          const css=document.createElement('style');
          css.textContent=`html,body{background:transparent!important;margin:0!important;overflow:hidden!important}
            body > :not(#native-pixel-fixture){display:none!important}
            #native-pixel-fixture{position:fixed;inset:0;z-index:2147483647}
            #native-pixel-fixture > * {position:absolute;margin:0;border:0}`;
          document.head.append(css);
          const root=document.createElement('div');root.id='native-pixel-fixture';
          const board=document.createElement('canvas');
          board.style.cssText='left:37px;top:43px;width:231px;height:103px;image-rendering:pixelated';
          const dpr=devicePixelRatio;
          board.width=Math.round(231*dpr);board.height=Math.round(103*dpr);
          const ctx=board.getContext('2d');
          const pixels=ctx.createImageData(board.width,board.height);
          for(let y=0;y<board.height;y++)for(let x=0;x<board.width;x++){
            const i=(y*board.width+x)*4,v=((x+y)&1)?255:0;
            pixels.data[i]=pixels.data[i+1]=pixels.data[i+2]=v;pixels.data[i+3]=255;
          }
          ctx.putImageData(pixels,0,0);
          const text=document.createElement('div');
          text.style.cssText='left:37px;top:147px;width:231px;height:89px;background:#151923;color:#eee;font:17px/1.3 sans-serif;padding:4px;box-sizing:border-box';
          text.innerHTML='Passive planner text 0123456789<br>Native resolution · Search nodes';
          root.append(board,text);document.body.append(root);
          return {width:innerWidth,height:innerHeight,dpr};
        })()""")
        layout=wait(lambda e:e.get("kind")=="evaluation" and e.get("id")==1)["value"]
        assert layout and layout["width"]>=300 and layout["height"]>=240,layout
        assert abs(layout["dpr"]-requested_scale)<.02, ("DPR not established",layout)
        print(f"PIXEL {prefix} viewport: {layout}",flush=True)
        send("ready",ready=True)
        full={"x":0,"y":0,"width":layout["width"],"height":layout["height"]}
        send("regions",rects=[full],visual_rects=[full],mode="planner")
        first=capture(f"{prefix}-full")
        second=None
        if test_crop:
            # Odd logical coordinates and widths exercise fractional DPR
            # mapping across the source crop and its native destination.
            crops=[{"x":37,"y":43,"width":231,"height":193}]
            send("regions",rects=[full],visual_rects=crops,mode="planning")
            second=capture(f"{prefix}-cropped")
        return layout,first,second
    finally:
        try: send("quit")
        except (BrokenPipeError,OSError): pass
        try: host.stdin.close()
        except BrokenPipeError: pass
        try: host.wait(timeout=8)
        except subprocess.TimeoutExpired:
            host.kill();host.wait()
        log.close()
        while not events.empty():
            events.get_nowait()

layout,full,cropped=run(host_path,"quick",True)
# Spectacle returns the actual physical output. Use its ratio to CSS viewport,
# not a guess from monitor names.
sx=sy=layout["dpr"]
print(f"PIXEL compositor {full.size}, browser DPR={sx:.5f}",flush=True)
# A forced Qt scale factor can produce a smaller logical layer surface than
# the test output; its page origin still lies at native output (0,0). Confirm
# visible fixture pixels are at the expected physical coordinates.
alpha_box=full.getchannel("A").getbbox()
expected=(round(37*sx),round(43*sy),round(268*sx),round(236*sy))
assert alpha_box and all(abs(a-b)<=2 for a,b in zip(alpha_box,expected)),(alpha_box,expected)
boxes={
    "checkerboard":(41,47,264,142),
    "text":(41,150,264,230),
}
def physical_box(box):
    return (round(box[0]*sx),round(box[1]*sy),round(box[2]*sx),round(box[3]*sy))
def measure(label,a,b):
    results={}
    for name,box in boxes.items():
        xx=a.crop(physical_box(box)); yy=b.crop(physical_box(box))
        diff=ImageChops.difference(xx,yy).convert("RGB")
        n=xx.width*xx.height
        hist=diff.histogram()
        mean=sum((i%256)*count for i,count in enumerate(hist))/(3*n)
        different=sum(1 for p in diff.get_flattened_data() if p!=(0,0,0))/n
        results[name]=(mean,different)
        print(f"PIXEL {label} {name}: mean RGB error={mean:.6f}, unequal={different:.6f}",flush=True)
    return results

delta=measure("full→crop",full,cropped)
# Exact at integer scaling; a negligible tolerance accounts for alpha rounding.
for mean,unequal in delta.values():
    assert mean < .20 and unequal < .02, "Crop changed native browser pixels"

direct=os.environ.get("OVEREXILE_DIRECT_HOST")
if direct:
    direct_layout,reference,_=run(direct,"direct",False)
    assert direct_layout==layout and reference.size==full.size,(direct_layout,layout)
    direct_delta=measure("direct→crop",reference,cropped)
    for mean,unequal in direct_delta.values():
        assert mean<.20 and unequal<.02,"Cropped browser not native-resolution"
print("PIXEL native-resolution crop comparison passed",flush=True)
