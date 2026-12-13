"""Profile/verify the private projection transport inside virtual KWin."""
import base64
import io
import json
import math
import os
from pathlib import Path
import queue
import re
import statistics
import subprocess
import threading
import time

from PIL import Image, ImageDraw

tmp=Path(os.environ["OE_TMP"])
host_path=os.environ.get("OVEREXILE_KDE_HOST","target/kde-overlay/overexile-kde-host")
coalesced=os.environ.get("OVEREXILE_EXPECT_COALESCED")=="1"
real_effect=os.environ.get("OVEREXILE_TEST_POWER_IMAGE")
log_path=tmp/"transport-host.log"
with log_path.open("w") as log:
    host=subprocess.Popen([host_path],stdin=subprocess.PIPE,stdout=subprocess.PIPE,
        stderr=log,text=True,env=dict(os.environ,OVEREXILE_PROFILE_PROJECTION="1",OVEREXILE_DEBUG_SURFACE="1"))
    events=queue.Queue()
    acks={}
    def reader():
        for line in host.stdout:
            event=json.loads(line)
            if event.get("kind")=="projection-presented":
                acks[event["generation"]]=time.perf_counter()
            else:
                events.put(event)
    threading.Thread(target=reader,daemon=True).start()
    def send_batch(commands):
        data="".join(json.dumps(c,separators=(",",":"))+"\n" for c in commands)
        start=time.perf_counter()
        host.stdin.write(data)
        host.stdin.flush()
        return len(data), (time.perf_counter()-start)*1000
    def send(cmd,**args):
        return send_batch([{"cmd":cmd,**args}])
    def wait_event(predicate,timeout=20):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            if host.poll() is not None: raise AssertionError(f"Host exited {host.returncode}")
            try: item=events.get(timeout=.2)
            except queue.Empty: continue
            if predicate(item): return item
        raise AssertionError("Host event timed out")
    def presented():
        trace=log_path.read_text()
        return [(int(g),float(r),float(c)) for g,r,c in re.findall(
            r"projection-present generation=(\d+) raster_ms=([\d.]+) commit_ms=([\d.]+)",trace)]
    def wait_generation(generation,timeout=8):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            if host.poll() is not None: raise AssertionError(f"Host exited {host.returncode}")
            sample=presented()
            if any(g==generation for g,_,_ in sample): return sample
            time.sleep(.01)
        raise AssertionError(f"Projection generation {generation} not presented")
    def fixture(count,frame_id):
        bitmap=Image.new("RGBA",(2560,1440))
        draw=ImageDraw.Draw(bitmap)
        nodes=[];paths=[];clips=[]
        previous=None;cols=40;rows=math.ceil(count/cols)
        for i in range(count):
            x=350+(i%cols)*1840/cols+math.sin(i*1.7)*5+.23
            y=120+(i//cols)*1200/rows+math.cos(i*.9)*5+.37
            kind,color=("missing","#00e5ff") if i%2 else ("incorrect","#ff3545")
            nodes.append(dict(x=x,y=y,r=9.5,kind=kind,color=color))
            clips.append(dict(x=x-36.2,y=y-28.4,width=72.4,height=40.8))
            if previous and i%cols:
                px,py=previous
                paths.append(dict(points=[[px,py],[(px+x)/2,(py+y)/2+3],[x,y]],
                                  width=4.5,kind=kind,color=color))
            previous=(x,y)
            draw.ellipse((x-7,y-7,x+7,y+7),outline=(90,255,110,200),width=2)
            draw.line((x-17,y-19,x+17,y-19),fill=(90,255,110,200),width=2)
            draw.line((x-17,y-15,x+12,y-15),fill=(255,255,255,180),width=2)
        if real_effect:
            bitmap=Image.open(real_effect).convert("RGBA")
            # A normal user's guide has far fewer differing connections
            # than visible power-label clips. Keep the synthetic full-shape
            # fixture as the adversarial backlog test by default.
            nodes=nodes[:75];paths=paths[:75]
        png=io.BytesIO();bitmap.save(png,format="PNG")
        send("site-image",frame_id=frame_id,data_url="data:image/png;base64,"+base64.b64encode(png.getvalue()).decode())
        return dict(frame_id=frame_id,matrix=[1.013,0,0,.997,4.3,-2.1],
            source_rect=dict(x=0,y=0,width=2560,height=1440),
            clip=dict(x=330,y=85,width=1840,height=1300),
            power_layer=True,power_clip=clips,nodes=nodes,paths=paths)
    panel=dict(x=0,y=0,width=100,height=100)
    def game_regions():
        return dict(cmd="regions",rects=[panel],visual_rects=[panel],mode="game")
    def frame(generation,projection):
        p=dict(projection,matrix=[1.013,0,0,.997,generation*.83,math.sin(generation*.1)*8])
        return dict(cmd="projection",generation=generation,projection=p)
    try:
        send("init",data_dir=str(tmp/"profile"),url="https://app.solvedexile.com/poe2",
             script="",planner_only=False)
        send("configure",x=0,y=0,width=2560,height=1440)
        send("show",visible=True)
        wait_event(lambda e:e.get("kind")=="loaded")
        send("ready",ready=True)
        send_batch([game_regions()])
        generation=1
        for count in (500,1000):
            p=fixture(count,42+count)
            send_batch([frame(generation,p)])
            wait_generation(generation)
            generation+=1
            burst=12
            first=generation;last=first+burst-1
            commands=[frame(generation+i,p) for i in range(burst)]
            started=time.perf_counter()
            byte_count,send_ms=send_batch(commands)
            sample=wait_generation(last)
            elapsed=(time.perf_counter()-started)*1000
            rendered=[(g,r,c) for g,r,c in sample if first<=g<=last]
            generation=last+1
            med_r=statistics.median(r for _,r,_ in rendered)
            med_c=statistics.median(c for _,_,c in rendered)
            print(f"TRANSPORT clips={count} burst={burst} bytes={byte_count} rendered={len(rendered)} "
                  f"send_ms={send_ms:.2f} last_present_ms={elapsed:.2f} "
                  f"raster_median_ms={med_r:.3f} commit_median_ms={med_c:.3f}",flush=True)
            if coalesced:
                assert 1<=len(rendered)<=burst//2, "Queued stale projections were rendered individually"
                assert rendered[-1][0]==last
        if coalesced:
            # All short commands fit within a single input read batch. A
            # clear/layout/visibility change must invalidate the pending
            # frame before presentation, even if a timer has been scheduled.
            small=dict(frame_id=None,matrix=[1,0,0,1,0,0],
                source_rect=dict(x=0,y=0,width=2560,height=1440),
                nodes=[dict(x=800,y=600,r=12,kind="missing",color="#00e5ff")],paths=[])
            send_batch([frame(100,small),dict(cmd="projection",generation=0,projection=None),
                        frame(100,small),frame(99,small)])
            time.sleep(.2)
            assert not any(g in (99,100) for g,_,_ in presented()),"Null clear allowed stale frame"
            send_batch([frame(101,small),dict(cmd="regions",rects=[panel],visual_rects=[panel],mode="collapsed"),game_regions()])
            time.sleep(.2)
            assert not any(g==101 for g,_,_ in presented()),"Layout clear allowed stale frame"
            send_batch([frame(102,small),dict(cmd="ready",ready=False),dict(cmd="ready",ready=True)])
            time.sleep(.2)
            assert not any(g==102 for g,_,_ in presented()),"Readiness clear allowed stale frame"
            send_batch([frame(103,small),dict(cmd="configure",x=0,y=0,width=2560,height=1440)])
            time.sleep(.2)
            assert not any(g==103 for g,_,_ in presented()),"Geometry clear allowed stale frame"
            # A tooltip contributes visual pixels only. It must not cancel
            # either a just-queued native frame or its already presented
            # markers, unlike an interactive-layout/mode change.
            tooltip=dict(x=220,y=240,width=140,height=70)
            tooltip_regions=dict(cmd="regions",rects=[panel],visual_rects=[panel,tooltip],mode="game")
            send_batch([game_regions(),frame(104,small),tooltip_regions])
            wait_generation(104)
            time.sleep(.15)
            output=tmp/"transport-tooltip-shown.png"
            result=subprocess.run(["spectacle","-b","-n","-f","-o",str(output)],capture_output=True,timeout=8)
            assert result.returncode==0 and output.exists()
            assert Image.open(output).convert("RGBA").getpixel((800,600))[3]>80,"Tooltip erased queued projection"
            send_batch([game_regions()])
            time.sleep(.15)
            output=tmp/"transport-tooltip-hidden.png"
            result=subprocess.run(["spectacle","-b","-n","-f","-o",str(output)],capture_output=True,timeout=8)
            assert result.returncode==0 and output.exists()
            assert Image.open(output).convert("RGBA").getpixel((800,600))[3]>80,"Tooltip removal erased presented projection"
            # A settings change re-composites the existing frame without a
            # new game capture or projection generation.
            original=Image.open(output).convert("RGBA").getpixel((800,600))[3]
            for percent in (50,0,100):
                send_batch([dict(game_regions(),projection_opacity=percent)])
                time.sleep(.15)
                output=tmp/f"transport-opacity-{percent}.png"
                result=subprocess.run(["spectacle","-b","-n","-f","-o",str(output)],capture_output=True,timeout=8)
                assert result.returncode==0 and output.exists()
                alpha=Image.open(output).convert("RGBA").getpixel((800,600))[3]
                assert abs(alpha-round(original*percent/100))<=2,(percent,original,alpha)

            # Force several distinct backing buffers to be used. Old
            # marker locations must be transparent while the newest one is
            # still visible, not merely after a full null/resize clear.
            points=[(800,600),(1120,480),(1480,780),(1720,1080),(960,900)]
            for i,(x,y) in enumerate(points[1:],105):
                moved=dict(small,nodes=[dict(x=x,y=y,r=12,kind="missing",color="#00e5ff")])
                send_batch([frame(i,moved)])
                wait_generation(i)
            time.sleep(.15)
            output=tmp/"transport-pan.png"
            result=subprocess.run(["spectacle","-b","-n","-f","-o",str(output)],capture_output=True,timeout=8)
            assert result.returncode==0 and output.exists()
            image=Image.open(output).convert("RGBA")
            assert image.getpixel(points[-1])[3]>80,"Newest marker disappeared after partial paint"
            assert all(image.getpixel(point)[3]==0 for point in points[:-1]),"Old backing buffer pixels survived pan"
            # A logically hidden but mapped layer must clear *both* the
            # browser and projection surfaces, not just unmap the window.
            send("show",visible=False)
            time.sleep(.25)
            hidden_path=tmp/"transport-logically-hidden.png"
            result=subprocess.run(["spectacle","-b","-n","-f","-o",str(hidden_path)],capture_output=True,timeout=8)
            assert result.returncode==0 and hidden_path.exists()
            assert Image.open(hidden_path).convert("RGBA").getchannel("A").getbbox() is None, \
                "Logical hide retained browser or projection alpha"
            send("show",visible=True);send_batch([game_regions(),frame(110,small)])
            wait_generation(110)
            send("projection",generation=111,projection=None)
            # A screenshot from this private compositor proves full alpha
            # clearing after the latest visible projection.
            time.sleep(.25)
            output=tmp/"transport-cleared.png"
            result=subprocess.run(["spectacle","-b","-n","-f","-o",str(output)],capture_output=True,timeout=8)
            assert result.returncode==0 and output.exists()
            image=Image.open(output).convert("RGBA")
            assert all(image.getpixel(point)[3]==0 for point in points),"Visible old projection survived clear"
            print("TRANSPORT latest-frame, visual-only tooltip preservation, multi-buffer pan, and null/layout/readiness/geometry invalidation passed",flush=True)
        if real_effect:
            # Normal 60Hz camera motion rather than an unpaced 12-frame
            # burst. Time acknowledgments at the private pipe boundary.
            generation=200
            for count in (500,1000):
                projection=fixture(count,count+4000)
                sent={}
                started=time.perf_counter()
                for i in range(60):
                    remaining=started+i/60-time.perf_counter()
                    if remaining>0: time.sleep(remaining)
                    g=generation+i
                    sent[g]=time.perf_counter()
                    send_batch([frame(g,projection)])
                last=generation+59
                sample=wait_generation(last)
                # The debug event follows the matching stderr observation.
                end=time.monotonic()+1
                while last not in acks and time.monotonic()<end: time.sleep(.001)
                assert last in acks,"Newest power frame was not acknowledged"
                times=[(acks[g]-at)*1000 for g,at in sent.items() if g in acks]
                rendered=[(g,r,c) for g,r,c in sample if g in sent]
                rate=len(times)/(acks[last]-started)
                median_r=statistics.median(r for _,r,_ in rendered)
                median_commit=statistics.median(c for _,_,c in rendered)
                print(f"TRANSPORT real-power-60Hz clips={count} presented={len(times)}/60 rate={rate:.1f}Hz "
                      f"age_median_ms={statistics.median(times):.2f} raster_median_ms={median_r:.3f} "
                      f"commit_median_ms={median_commit:.3f}",flush=True)
                generation+=60
    finally:
        try:send("quit")
        except (BrokenPipeError,OSError):pass
        try:host.stdin.close()
        except BrokenPipeError:pass
        try:host.wait(timeout=8)
        except subprocess.TimeoutExpired:
            host.kill();host.wait()
