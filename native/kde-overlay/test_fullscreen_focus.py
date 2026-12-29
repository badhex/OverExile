"""Verify the real focus guard against an isolated KWin/XWayland server."""
import ctypes as C
import json
import os
from pathlib import Path
import queue
import re
import signal
import subprocess
import threading
import time
import uuid

from PIL import Image

root = Path(os.environ['OE_TMP'])
assert root.name.startswith('overexile-fullscreen-focus.')
assert Path(os.environ['XDG_RUNTIME_DIR']) == root / 'runtime'
assert Path(os.environ['HOME']) == root / 'home'
assert os.environ['WAYLAND_DISPLAY'] == 'overexile-fullscreen-focus'
assert re.fullmatch(r':\d+(\.\d+)?', os.environ['DISPLAY'])
assert Path(os.environ['XDG_RUNTIME_DIR'], os.environ['WAYLAND_DISPLAY']).is_socket()
# The wrapper itself is a child of the private compositor. Verify its D-Bus
# owner before opening the XWayland display or issuing any fixture requests.
parent = int(Path(f'/proc/{os.getppid()}/stat').read_text().rsplit(')', 1)[1].split()[1])
owner = subprocess.check_output(['gdbus','call','--session','--dest','org.freedesktop.DBus',
    '--object-path','/org/freedesktop/DBus','--method','org.freedesktop.DBus.GetConnectionUnixProcessID',
    'org.kde.KWin'], text=True)
assert re.fullmatch(rf'\(uint32 {parent},\)\s*', owner) and \
    Path(f'/proc/{parent}/comm').read_text().strip() == 'kwin_wayland', owner

# Create only our own X11 game/dock/foreign fixture windows. XWayland's
# public EWMH metadata gives independent evidence of the compositor stacking.
x11 = C.CDLL('libX11.so.6')
def signature(name, result, *args):
    fn = getattr(x11, name); fn.restype = result; fn.argtypes = args
    return fn
ptr, ulong, integer = C.c_void_p, C.c_ulong, C.c_int
open_display = signature('XOpenDisplay', ptr, C.c_char_p)
default_root = signature('XDefaultRootWindow', ulong, ptr)
create_window = signature('XCreateSimpleWindow', ulong, ptr, ulong, integer, integer,
                          C.c_uint, C.c_uint, C.c_uint, ulong, ulong)
atom = signature('XInternAtom', ulong, ptr, C.c_char_p, integer)
store_name = signature('XStoreName', integer, ptr, ulong, C.c_char_p)
change_property = signature('XChangeProperty', integer, ptr, ulong, ulong, ulong,
                            integer, integer, ptr, integer)
map_window = signature('XMapWindow', integer, ptr, ulong)
destroy_window = signature('XDestroyWindow', integer, ptr, ulong)
flush = signature('XFlush', integer, ptr)
close_display = signature('XCloseDisplay', integer, ptr)
send_event = signature('XSendEvent', integer, ptr, ulong, integer, C.c_long, ptr)

class ClientMessage(C.Structure):
    _fields_ = [('type', integer), ('serial', ulong), ('send_event', integer),
                ('display', ptr), ('window', ulong), ('message_type', ulong),
                ('format', integer), ('data', C.c_long * 5)]
class Event(C.Union):
    _fields_ = [('message', ClientMessage), ('pad', C.c_long * 24)]

display = open_display(None)
assert display
desktop_root = default_root(display)
def intern(name):return atom(display, name.encode(), 0)
def atoms(window, property_name, values):
    data = (ulong * len(values))(*(intern(value) for value in values))
    change_property(display, window, intern(property_name), 4, 32, 0, C.cast(data, ptr), len(values))
def fixture(title, x, y, width, height, color, kind=None, state=None):
    window = create_window(display, desktop_root, x, y, width, height, 0, 0, color)
    store_name(display, window, title.encode())
    if kind:atoms(window, '_NET_WM_WINDOW_TYPE', [kind])
    if state:atoms(window, '_NET_WM_STATE', [state])
    map_window(display, window);flush(display)
    return window
def activate(window):
    # This request targets only the synthetic window of this private test.
    event=Event();event.message=ClientMessage(33,0,1,display,window,intern('_NET_ACTIVE_WINDOW'),32,
                                            (C.c_long*5)(2,0,0,0,0))
    send_event(display,desktop_root,0,(1<<20)|(1<<19),C.byref(event));flush(display)
def property_text(window, name):
    target=['-root'] if window==desktop_root else ['-id',hex(window)]
    return subprocess.check_output(['xprop',*target,name],text=True,timeout=3)
def ids(name):return [int(value,16) for value in re.findall(r'0x[0-9a-f]+',property_text(desktop_root,name))]
def active(window):return ids('_NET_ACTIVE_WINDOW') == [window]
def above(window):return '_NET_WM_STATE_ABOVE' in property_text(window,'_NET_WM_STATE')
def wait_until(test, description, timeout=5):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        if test():return
        time.sleep(.06)
    raise AssertionError(description)

host=None
log=(root/'host.log').open('w')
try:
    dock=fixture('Private desktop bar',0,560,900,40,0x201040,'_NET_WM_WINDOW_TYPE_DOCK')
    game=fixture('Path of Exile 2',0,0,900,600,0x304050,state='_NET_WM_STATE_FULLSCREEN')
    wait_until(lambda: game in ids('_NET_CLIENT_LIST_STACKING') and dock in ids('_NET_CLIENT_LIST_STACKING'),
               'Synthetic game and dock were not managed')
    activate(game)
    wait_until(lambda: active(game) and '_NET_WM_STATE_FULLSCREEN' in property_text(game,'_NET_WM_STATE'),
               'Synthetic game did not become active fullscreen')
    assert not above(game), 'Initial game stacking fixture was not normal'

    path=os.environ.get('OVEREXILE_KDE_HOST','target/kde-overlay/overexile-kde-host')
    host=subprocess.Popen([path],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log,text=True,
                          env=dict(os.environ,WAYLAND_DEBUG='client'))
    events=queue.Queue();observed=[]
    def reader():
        for line in host.stdout:
            event=json.loads(line);observed.append(event);events.put(event)
    threading.Thread(target=reader,daemon=True).start()
    def send(cmd, **args):
        host.stdin.write(json.dumps(dict(cmd=cmd,**args))+'\n');host.stdin.flush()
    def wait(predicate,timeout=12):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            if host.poll() is not None:raise AssertionError(f'Host exited {host.returncode}')
            try:e=events.get(timeout=.2)
            except queue.Empty:continue
            if predicate(e):return e
        raise AssertionError('Native event not received')
    def dbus(method,*args,path='/kglobalaccel',interface='org.kde.KGlobalAccel'):
        return subprocess.check_output(['gdbus','call','--session','--dest','org.kde.kglobalaccel',
                '--object-path',path,'--method',interface+'.'+method,*args],text=True,timeout=4)
    panel=dict(x=450,y=0,width=450,height=600)
    def screenshot(name):
        path = root / (name + '.png')
        subprocess.run(['spectacle','-b','-n','-f','-o',str(path)], check=True, capture_output=True, timeout=8)
        with Image.open(path) as image:
            return image.convert('RGB')
    def game_pixels():
        image = screenshot('game-overlay')
        # Two independent surfaces: raster glow on the left, browser panel on the right.
        r,g,b = image.getpixel((250,250))
        return g > 120 and g > r + 30 and image.getpixel((650,250)) == (194,69,153)
    def enable():
        send('ready',ready=True)
        send('show',visible=True)
        send('regions',rects=[panel],visual_rects=[panel],mode='game')
        send('hotkey-enabled',enabled=True)
        wait(lambda e:e.get('kind')=='hotkey-status' and e.get('registered') is True)
    def invoke_search():
        time.sleep(.2) # The native shortcut intentionally debounces repeated invocations.
        component=dbus('getComponent','OverExile')
        component_path=re.search(r"(/component/[^' ,)]+)",component).group(1)
        dbus('invokeShortcut','overexile-search',path=component_path,interface='org.kde.kglobalaccel.Component')
    def expect_native_focus():
        wait(lambda e:e.get('kind')=='hotkey')
        wait(lambda e:e.get('kind')=='focus' and e.get('native') is True)
        send('evaluate',id=7,script="document.activeElement?.id")
        assert wait(lambda e:e.get('kind')=='evaluation' and e.get('id')==7)['value']=='private-focus-input'
    def open_focus():
        # A panel which was behind the fullscreen game must stay there, while
        # a panel already visible before the click must keep its place.
        geometry = subprocess.check_output(['xwininfo','-id',hex(dock)], text=True)
        dock_y = int(re.search(r'Absolute upper-left Y:\s+(-?\d+)', geometry)[1])
        point=(650,dock_y+20)
        visible_before=screenshot('panel-before-focus').getpixel(point)==(32,16,64)
        invoke_search();expect_native_focus()
        assert not above(game), 'Focusing the overlay promoted the game over unrelated windows'
        wait_until(lambda: (screenshot('panel-over-overlay').getpixel(point)==(32,16,64)) == visible_before,
                   'Planner keyboard focus changed the visibility of the taskbar')
        assert not active(game),'Game was reactivated instead of preserving overlay keyboard focus'

    def disable():
        send('regions',rects=[panel],visual_rects=[panel],mode='collapsed')
        wait(lambda e:e.get('kind')=='hotkey-status' and e.get('registered') is False)

    send('init',url='https://app.solvedexile.com/poe2',data_dir=str(root/'profile'),planner_only=False,
         script="window.__overexile={openSearch(){const i=document.createElement('input');i.id='private-focus-input';document.body.append(i);i.focus();}};")
    send('configure',x=0,y=0,width=900,height=600,target_id=game)
    wait(lambda e:e.get('kind')=='loaded',20)
    def current_plugin():
        names=subprocess.check_output(['gdbus','call','--session','--dest','org.freedesktop.DBus',
            '--object-path','/org/freedesktop/DBus','--method','org.freedesktop.DBus.ListNames'],text=True)
        matches=re.findall(rf'org\.overexile\.FocusGuard\.p{host.pid}\.u([0-9a-f]{{32}})',names)
        assert len(matches)<=1,'Duplicate stacking lease endpoints'
        return 'overexile-focus-'+str(uuid.UUID(hex=matches[0])) if matches else None
    def script_loaded(plugin):
        if not plugin:return False
        result=subprocess.check_output(['gdbus','call','--session','--dest','org.kde.KWin',
            '--object-path','/Scripting','--method','org.kde.kwin.Scripting.isScriptLoaded',plugin],text=True)
        return result.strip()=='(true,)'
    def unload_script(plugin):
        subprocess.check_call(['gdbus','call','--session','--dest','org.kde.KWin',
            '--object-path','/Scripting','--method','org.kde.kwin.Scripting.unloadScript',plugin])
        wait_until(lambda:not script_loaded(plugin),'Idle private script did not unload')
    plugin=current_plugin()
    assert script_loaded(plugin),'Private stacking script did not load'
    if os.getenv('OVEREXILE_TEST_FOCUS_STALL')=='1':
        # The helper must not replay this click after its timeout once
        # the synthetic foreign window owns focus.
        unload_script(plugin)
        enable();invoke_search()
        wait(lambda e:e.get('kind')=='focus' and e.get('active') is True and e.get('native') is False)
        foreign=fixture('Private unrelated window',120,100,400,300,0x504040)
        wait_until(lambda:foreign in ids('_NET_CLIENT_LIST_STACKING'),'Foreign fixture was not mapped')
        activate(foreign)
        wait_until(lambda:active(foreign),'Private unrelated fixture did not take focus')
        wait(lambda e:e.get('kind')=='focus' and e.get('active') is False,3)
        wait_until(lambda:script_loaded(current_plugin()),'Stacking did not recover with another app focused',timeout=7)
        time.sleep(.25)
        assert active(foreign) and not any(e.get('kind')=='focus' and e.get('native') is True for e in observed), \
            'Timed-out keyboard request stole foreign focus'
        assert not above(game)
        activate(game);wait_until(lambda:active(game),'Synthetic game could not regain focus')
        invoke_search();expect_native_focus()
        assert not above(game),'Unavailable compositor unexpectedly promoted the game'
        print('FULLSCREEN stalled script revoked old request; new explicit opening retained keyboard access',flush=True)
        send('quit');host.wait(timeout=6)
        assert host.returncode==0
        raise SystemExit(0)
    # Keep the browser open between two game sessions. A missing KWin
    # script must be restored on the new game without a keyboard request.
    send('unconfigure')
    destroy_window(display,game);flush(display)
    wait_until(lambda:game not in ids('_NET_CLIENT_LIST_STACKING'),'Previous game did not close')
    unload_script(plugin)
    game=fixture('Path of Exile 2',0,0,900,600,0x304050,state='_NET_WM_STATE_FULLSCREEN')
    activate(game)
    wait_until(lambda:active(game),'New game did not take focus')
    send('configure',x=0,y=0,width=900,height=600,target_id=game)
    wait_until(lambda:script_loaded(current_plugin()),'Missing script after reopening the game')
    plugin=current_plugin()
    send('script', script="""const patch=document.createElement('div');patch.style.cssText=
        'position:fixed;inset:0;z-index:2147483647;pointer-events:none;background:#c24599';
        document.body.appendChild(patch)""")
    # The Items guide and its launcher are two separate crops of one
    # pointer-only surface. Neither may drop behind the game on a slow reply.
    button=dict(x=100,y=400,width=100,height=40)
    def guide_pixels():
        image=screenshot('items-guide')
        return all(image.getpixel(p)==(194,69,153) for p in [(150,420),(650,250)])
    send('ready',ready=True)
    send('show',visible=True)
    send('regions',rects=[panel,button],mode='guide',guide_frame=panel)
    wait_until(guide_pixels,'The guide and its button did not appear')
    host.send_signal(signal.SIGSTOP)
    try:
        time.sleep(1.8)
        assert guide_pixels(),'A delayed guide reply hid the guide or its button'
    finally:
        host.send_signal(signal.SIGCONT)
    time.sleep(.4)
    assert current_plugin()==plugin and script_loaded(plugin) and guide_pixels()
    assert active(game),'A slow guide took focus from the game'
    print('FULLSCREEN guide and launcher stayed visible through a delayed helper reply',flush=True)
    # KWin may also discard the script independently. Once absence is
    # confirmed, there is no reason to wait out the slow-reply allowance.
    unload_script(plugin)
    wait_until(lambda:script_loaded(current_plugin()),'Guide stacking was slow to recover',timeout=1.4)
    plugin=current_plugin()
    wait_until(guide_pixels,'The open guide was lost when KWin dropped the script')
    assert active(game)
    print('FULLSCREEN missing guide script recovered without a click',flush=True)
    enable()
    send('projection',generation=1,projection={'nodes':[dict(x=250,y=250,r=22,kind='missing',color='#12ff15')],
         'paths':[],'matrix':[1,0,0,1,0,0],'source_rect':dict(x=0,y=0,width=900,height=600)})
    wait_until(game_pixels,'Both overlay surfaces must paint above the focused game',timeout=10)
    assert active(game)
    print('FULLSCREEN planner and highlights returned on the new game window',flush=True)
    # Suspend just our private helper until KWin releases its constraints,
    # as can happen across a long desktop pause. No click or shortcut follows.
    host.send_signal(signal.SIGSTOP)
    try:
        wait_until(lambda:not script_loaded(plugin),'KWin did not retire the stalled helper script')
        wait_until(lambda:not game_pixels(),'The game never covered the stalled overlay')
    finally:
        host.send_signal(signal.SIGCONT)
    wait_until(lambda:script_loaded(current_plugin()),'Lost stacking script did not recover automatically',timeout=7)
    plugin=current_plugin()
    wait_until(game_pixels,'Planner or raster stayed below the game after recovery')
    assert active(game) and not above(game),'Recovery changed game focus or stacking flags'
    print('FULLSCREEN recovered the planner and raster without a keyboard request',flush=True)
    open_focus()
    print('FULLSCREEN native keyboard, planner and raster above game, taskbar visibility preserved',flush=True)
    disable()
    wait_until(lambda:not above(game),'Collapsing the overlay did not restore original flags')
    print('FULLSCREEN collapse restored stacking',flush=True)

    activate(game);wait_until(lambda:active(game),'Game fixture could not regain focus')
    enable();open_focus()
    foreign=fixture('Private unrelated window',0,0,900,560,0x504040)
    wait_until(lambda:foreign in ids('_NET_CLIENT_LIST_STACKING'),'Foreign fixture was not mapped')
    activate(foreign)
    wait_until(lambda:active(foreign) and not above(game),'Foreign focus did not restore game stacking')
    send('projection',generation=2,projection={'nodes':[dict(x=250,y=250,r=22,kind='missing',color='#12ff15')],
         'paths':[],'matrix':[1,0,0,1,0,0],'source_rect':dict(x=0,y=0,width=900,height=600)})
    def foreign_pixels():
        image = screenshot('foreign-over-overlay')
        return all(image.getpixel(p) == (80,64,64) for p in [(250,250),(650,250)])
    wait_until(foreign_pixels, 'A raised application must cover both the browser and the raster',timeout=10)
    print('FULLSCREEN unrelated window covered both overlay surfaces',flush=True)

    # Re-arm the shortcut after the new, explicit game interaction.
    send('hotkey-enabled',enabled=False)
    wait(lambda e:e.get('kind')=='hotkey-status' and e.get('registered') is False)
    activate(game);wait_until(lambda:active(game),'Synthetic game could not regain focus')
    enable()
    wait_until(game_pixels, 'Returning to the game must reveal the original overlay', timeout=10)
    open_focus()
    host.kill();host.wait(timeout=5)
    wait_until(lambda:not above(game),'Compositor watchdog retained promotion after helper death',timeout=4)
    wait_until(lambda:not script_loaded(plugin),'Dead-helper stacking script did not unload itself',timeout=4)
    assert '_NET_WM_STATE_BELOW' not in property_text(game,'_NET_WM_STATE')
    print('FULLSCREEN helper crash watchdog restored original flags and unloaded its script',flush=True)
finally:
    if host is not None and host.poll() is None:
        try:send('quit')
        except (BrokenPipeError,ValueError):pass
        try:host.wait(timeout=6)
        except subprocess.TimeoutExpired:host.kill();host.wait()
    log.close()
    close_display(display)
