"""Repeated real-site paste through native keyboard focus in private KWin."""
import ctypes as C
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time

from PIL import ImageChops, ImageGrab

root = Path(os.environ['OE_TMP'])
assert root.name.startswith('overexile-clipboard-focus.')
assert Path(os.environ['HOME']) == root / 'home'
assert Path(os.environ['XDG_RUNTIME_DIR']) == root / 'runtime'
assert os.environ['WAYLAND_DISPLAY'] == 'overexile-clipboard-focus'
assert (root / 'runtime' / os.environ['WAYLAND_DISPLAY']).is_socket()
outer_name, outer_auth = os.environ['OE_OUTER_DISPLAY'], os.environ['OE_OUTER_AUTH']
assert Path(outer_auth).parent.name.startswith('xvfb-run.')
assert re.fullmatch(r':\d+(\.\d+)?', outer_name) and outer_name != os.environ['DISPLAY']
# Verify the private compositor owns the session before touching either
# X11 display or the private Wayland selection.
parent = int(Path(f'/proc/{os.getppid()}/stat').read_text().rsplit(')', 1)[1].split()[1])
owner = subprocess.check_output(['gdbus', 'call', '--session', '--dest', 'org.freedesktop.DBus',
    '--object-path', '/org/freedesktop/DBus', '--method', 'org.freedesktop.DBus.GetConnectionUnixProcessID',
    'org.kde.KWin'], text=True)
assert re.fullmatch(rf'\(uint32 {parent},\)\s*', owner)
assert Path(f'/proc/{parent}/comm').read_text().strip() == 'kwin_wayland'

x11, xtst = C.CDLL('libX11.so.6'), C.CDLL('libXtst.so.6')
ptr, ulong, integer = C.c_void_p, C.c_ulong, C.c_int


def signature(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, args
    return fn


open_display = signature(x11, 'XOpenDisplay', ptr, C.c_char_p)
close_display = signature(x11, 'XCloseDisplay', integer, ptr)
default_root = signature(x11, 'XDefaultRootWindow', ulong, ptr)
create_window = signature(x11, 'XCreateSimpleWindow', ulong, ptr, ulong, integer, integer,
                          C.c_uint, C.c_uint, C.c_uint, ulong, ulong)
atom = signature(x11, 'XInternAtom', ulong, ptr, C.c_char_p, integer)
store_name = signature(x11, 'XStoreName', integer, ptr, ulong, C.c_char_p)
change_property = signature(x11, 'XChangeProperty', integer, ptr, ulong, ulong, ulong,
                            integer, integer, ptr, integer)
map_window = signature(x11, 'XMapWindow', integer, ptr, ulong)
flush = signature(x11, 'XFlush', integer, ptr)
send_event = signature(x11, 'XSendEvent', integer, ptr, ulong, integer, C.c_long, ptr)
set_focus = signature(x11, 'XSetInputFocus', integer, ptr, ulong, integer, ulong)
keysym = signature(x11, 'XStringToKeysym', ulong, C.c_char_p)
keycode = signature(x11, 'XKeysymToKeycode', C.c_ubyte, ptr, ulong)
motion = signature(xtst, 'XTestFakeMotionEvent', integer, ptr, integer, integer, integer, ulong)
button = signature(xtst, 'XTestFakeButtonEvent', integer, ptr, C.c_uint, integer, ulong)
key = signature(xtst, 'XTestFakeKeyEvent', integer, ptr, C.c_uint, integer, ulong)


class ClientMessage(C.Structure):
    _fields_ = [('type', integer), ('serial', ulong), ('send_event', integer), ('display', ptr),
                ('window', ulong), ('message_type', ulong), ('format', integer), ('data', C.c_long * 5)]


class Event(C.Union):
    _fields_ = [('message', ClientMessage), ('pad', C.c_long * 24)]


display = open_display(None)
assert display
desktop_root = default_root(display)
outer_env = dict(os.environ, DISPLAY=outer_name, XAUTHORITY=outer_auth)
windows = subprocess.check_output(['xwininfo', '-root', '-tree'], env=outer_env, text=True)
match = re.search(r'(0x[0-9a-f]+)\s+"KDE Wayland Compositor[^"\n]*".*2560x1440', windows)
assert match, 'Private outer KWin window unavailable'
outer_id = int(match.group(1), 16)
outer_info = subprocess.check_output(['xwininfo', '-id', hex(outer_id)], env=outer_env, text=True)
xoff = int(re.search(r'Absolute upper-left X:\s*(-?\d+)', outer_info).group(1))
yoff = int(re.search(r'Absolute upper-left Y:\s*(-?\d+)', outer_info).group(1))
previous_auth = os.environ.get('XAUTHORITY')
os.environ['XAUTHORITY'] = outer_auth
try:
    outer = open_display(outer_name.encode())
finally:
    if previous_auth is None: os.environ.pop('XAUTHORITY', None)
    else: os.environ['XAUTHORITY'] = previous_auth
assert outer
set_focus(outer, outer_id, 2, 0)
flush(outer)


def intern(name): return atom(display, name.encode(), 0)


def fixture(title, width, height, fullscreen=False):
    window = create_window(display, desktop_root, 0, 0, width, height, 0, 0, 0x304050)
    store_name(display, window, title.encode())
    if fullscreen:
        state = (ulong * 1)(intern('_NET_WM_STATE_FULLSCREEN'))
        change_property(display, window, intern('_NET_WM_STATE'), 4, 32, 0, C.cast(state, ptr), 1)
    map_window(display, window)
    flush(display)
    return window


def activate(window):
    event = Event()
    event.message = ClientMessage(33, 0, 1, display, window, intern('_NET_ACTIVE_WINDOW'), 32,
                                  (C.c_long * 5)(2, 0, 0, 0, 0))
    send_event(display, desktop_root, 0, (1 << 20) | (1 << 19), C.byref(event))
    flush(display)


def ids(name):
    text = subprocess.check_output(['xprop', '-root', name], text=True, timeout=3)
    return [int(value, 16) for value in re.findall(r'0x[0-9a-f]+', text)]


def wait_until(test, label, timeout=8):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = test()
        if value: return value
        time.sleep(.06)
    raise AssertionError(label)


def trusted_click(rect):
    x, y, w, h = rect
    px, py = round(x + w / 2), round(y + h / 2)
    assert 0 <= px < 2560 and 0 <= py < 1440
    assert motion(outer, -1, xoff + px, yoff + py, 0)
    flush(outer); time.sleep(.08)
    assert button(outer, 1, 1, 0)
    flush(outer); time.sleep(.06)
    assert button(outer, 1, 0, 0)
    flush(outer)


def keys(*names):
    # Only the verified private outer KWin window sees these real UI keys.
    codes = [keycode(outer, keysym(name.encode())) for name in names]
    assert all(codes)
    for code, pressed in [(c, 1) for c in codes] + [(c, 0) for c in reversed(codes)]:
        assert key(outer, code, pressed, 0)
        flush(outer); time.sleep(.035)


game = fixture('Path of Exile 2', 2560, 1440, fullscreen=True)
wait_until(lambda: game in ids('_NET_CLIENT_LIST_STACKING'), 'Private fullscreen fixture is missing')
activate(game)
wait_until(lambda: ids('_NET_ACTIVE_WINDOW') == [game], 'Private fullscreen fixture did not activate')
log = (root / 'host.log').open('w')
host = subprocess.Popen([os.environ.get('OVEREXILE_KDE_HOST', 'target/kde-overlay/overexile-kde-host')],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True,
                        env=dict(os.environ, WAYLAND_DEBUG='client'))
events, lock = queue.Queue(), threading.Lock()
latest, layout, loaded, native_focus = None, None, False, False


def send(cmd, **args):
    with lock:
        host.stdin.write(json.dumps(dict(cmd=cmd, **args)) + '\n')
        host.stdin.flush()


def reader():
    global latest, layout, loaded, native_focus
    for line in host.stdout:
        event = json.loads(line)
        if event.get('kind') == 'navigation':
            latest = layout = None
            loaded = False
        elif event.get('kind') == 'loaded':
            loaded = True
        elif event.get('kind') == 'focus':
            native_focus = event.get('native') is True
        elif event.get('kind') == 'website' and loaded:
            body = json.loads(event['body'])
            if body.get('type') == 'snapshot':
                latest = body
                # Forward actual measured regions, as the desktop controller
                # does on every real website mode/dialog transition.
                current = (body['rects'], body['panel_rects'], body['mode'])
                if current != layout:
                    try: send('regions', rects=current[0], visual_rects=current[1], mode=current[2])
                    except (BrokenPipeError, ValueError): return
                    layout = current
        events.put(event)


threading.Thread(target=reader, daemon=True).start()
sequence = 0


def evaluate(script):
    global sequence
    sequence += 1
    send('evaluate', id=sequence, script=script)
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        if host.poll() is not None: raise AssertionError(f'Host exited {host.returncode}')
        try: event = events.get(timeout=.2)
        except queue.Empty: continue
        if event.get('kind') == 'evaluation' and event.get('id') == sequence: return event.get('value')
    raise AssertionError('Browser evaluation was not delivered')


def rect(selector):
    return evaluate(r"""(() => {for(const e of document.querySelectorAll(SELECTOR)){
        const r=e.getBoundingClientRect(),s=getComputedStyle(e);
        if(r.width<1||r.height<1||s.visibility!=='visible'||s.display==='none')continue;
        if(e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)))return [r.x,r.y,r.width,r.height];
      }return null})()""".replace('SELECTOR', json.dumps(selector)))


def click(selector):
    trusted_click(wait_until(lambda: rect(selector), f'Missing visible control {selector}'))


field = 'textarea[data-testid="build-import-textarea"]'
toggle = 'button[data-testid="import-paste-toggle"]'
tokens = ['SEB1:private-clipboard-one', 'SEB1:private-clipboard-two', 'SEB1:private-clipboard-three']
owners = []


def private_clipboard():
    return subprocess.run(['wl-paste', '--no-newline'], capture_output=True, text=True, timeout=3).stdout


def copy_from_external_source(value):
    # This selection belongs exclusively to our disposable compositor.
    owners.append(subprocess.Popen(['wl-copy', '--foreground', '--type', 'text/plain', value],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    wait_until(lambda: private_clipboard() == value, 'Synthetic clipboard source unavailable')


def open_import():
    welcome = '[data-testid="first-run-import"]'
    if rect(welcome): click(welcome)
    elif not rect(toggle): click('[data-testid="desk-builds-button"]')
    wait_until(lambda: rect(toggle) or rect('[data-testid="builds-import"]'), 'Import panel unavailable')
    if not rect(toggle): click('[data-testid="builds-import"]')
    if rect(field): click(field)
    else: click(toggle)  # disclosure alone must focus the actual textarea
    wait_until(lambda: native_focus, 'Native keyboard did not follow explicit import click')
    wait_until(lambda: evaluate('document.activeElement===document.querySelector(' + json.dumps(field) + ')'),
               'The actual import textarea did not receive focus')


def paste(value, count, replace=False):
    assert native_focus, 'DOM focus is not proof of a native keyboard seat'
    if replace: keys('Control_L', 'a')
    keys('Control_L', 'v')
    wait_until(lambda: evaluate('document.querySelector(' + json.dumps(field) + ')?.value===' + json.dumps(value)),
               'Ctrl+V did not deliver the external clipboard text')
    assert evaluate('window.__privatePastes') == [{'trusted': True, 'fixture': True}] * count


def private_screenshot():
    # Capture the one synthetic nested compositor output, never the user's
    # screen. ImageGrab opens only the already verified outer Xvfb display.
    auth = os.environ.get('XAUTHORITY')
    os.environ['XAUTHORITY'] = outer_auth
    try:
        return ImageGrab.grab(xdisplay=outer_name, bbox=(xoff, yoff, xoff+2560, yoff+1440)).convert('RGB')
    finally:
        if auth is None: os.environ.pop('XAUTHORITY', None)
        else: os.environ['XAUTHORITY'] = auth


def popup_open(selector):
    # Only the verified Qt layer-shell host installs the local compatibility
    # menu. The actual site's HTML select stays in place and keeps its state.
    anchor = wait_until(lambda: rect(selector), f'Missing select {selector}')
    before = private_screenshot()
    trusted_click(anchor)
    x,y,w,h=wait_until(lambda: rect('[data-overexile-select-menu]'), f'No visible picker for {selector}')
    assert native_focus, 'The browser lost native keyboard focus while opening the select'
    assert 0 <= x < x+w <= 2560 and 0 <= y < y+h <= 1440 and h<=380, (x,y,w,h)
    def cropped():
        return latest and latest['mode']=='game' and all(any(
            r['x']<=x+w/2<r['x']+r['width'] and r['y']<=y+h/2<r['y']+r['height'] for r in latest[key])
            for key in ('rects','panel_rects'))
    wait_until(cropped,'The menu did not establish its measured native crop')
    time.sleep(.2)
    after=private_screenshot()
    box=(round(x)+2,round(y)+2,round(x+w)-2,round(y+h)-2)
    delta=ImageChops.difference(before.crop(box),after.crop(box))
    peak=ImageChops.lighter(ImageChops.lighter(delta.getchannel('R'),delta.getchannel('G')),delta.getchannel('B'))
    changed=sum(peak.histogram()[13:])
    assert changed>(w-4)*(h-4)*.15, f'Menu pixels were not composed: {selector}'
    print(f'DROPDOWN visible in-page picker {selector} at {(x,y,w,h)}',flush=True)
    return (x,y,w,h)


def popup_closed():
    return not rect('[data-overexile-select-menu]')


def option_rect(index):
    return wait_until(lambda: rect(f'[data-overexile-select-menu] [data-overexile-option-index="{index}"]'),
                      f'Missing hit-testable real option {index}')


def dropdowns():
    # Actual site Tree dropdown (fresh local draft in this private profile).
    click('[data-testid="observatory-close"]')
    wait_until(lambda: latest and latest.get('mode')=='game' and latest.get('tree'),
               'Actual tree did not return before dropdown regression')
    selector='select[data-testid="tree-spec-select"]'
    count=evaluate(r"""(() => {const s=document.querySelector('select[data-testid="tree-spec-select"]');
      if(!s||!s.options.length||!s.options[s.options.length-1].textContent.includes('Manage trees'))return 0;
      window.__privateDropdownChanges=[];window.__privateDropdownClicks=[];
      document.addEventListener('click',e=>{const b=e.target.closest('[data-overexile-option-index]');
        if(b)window.__privateDropdownClicks.push({index:Number(b.dataset.overexileOptionIndex),trusted:e.isTrusted});},true);
      s.addEventListener('change',()=>window.__privateDropdownChanges.push(s.selectedIndex));return s.options.length;})()""")
    assert count>=2, 'Live tree selector did not expose its real options'
    popup_open(selector)
    # The fresh draft has one tree and the site's Manage trees action.
    # Use its native menu, not a JS value assignment or site click.
    trusted_click(option_rect(count-1))
    wait_until(popup_closed, 'Tree picker did not close after selection')
    wait_until(lambda: evaluate('window.__privateDropdownChanges.length===1'), 'Native Tree option did not reach the website')
    assert evaluate('window.__privateDropdownChanges')==[count-1]
    assert evaluate('window.__privateDropdownClicks')==[{'index':count-1,'trusted':True}]
    print('DROPDOWN trusted native option click invoked the real Tree change', flush=True)
    # The real Manage trees option opens a site-owned dialog. Close it
    # normally; leave the draft and site preference unchanged.
    wait_until(lambda: latest and latest.get('mode')=='planner', 'Actual Manage trees action did not open its site dialog')
    keys('Escape')
    wait_until(lambda: latest and latest.get('mode')=='game', 'Closing Manage trees did not restore Actual allocation')

    # A second ordinary select, with no site's special selector/classes,
    # must work too. It is a new temporary DOM-only control in this profile.
    assert evaluate(r"""(() => {
      const s=document.createElement('select');s.id='private-dropdown-fixture';
      s.style.cssText='position:fixed;left:48vw;top:16vh;width:220px;height:36px;z-index:300';
      s.append(new Option('Original','original'),new Option('Disabled','disabled'),new Option('Alternate','alternate'));
      s.options[1].disabled=true;
      s.addEventListener('change',()=>window.__privateSecondDropdown=s.value);
      document.body.append(s);return true;})()""") is True
    second='#private-dropdown-fixture'
    popup_open(second)
    trusted_click(option_rect(1)) # disabled option
    time.sleep(.15)
    assert evaluate('document.querySelector("#private-dropdown-fixture").value')=='original'
    assert evaluate('window.__privateSecondDropdown??null') is None
    if popup_closed(): popup_open(second)
    trusted_click(option_rect(2))
    wait_until(lambda: evaluate('window.__privateSecondDropdown==="alternate"'),
               'Second real select did not receive the native option click')
    wait_until(popup_closed,'Second picker retained its menu')
    popup_open(second)
    keys('Escape')
    wait_until(popup_closed,'Escape did not close the picker')
    # No stale game input/visual crop may survive selection or Escape.
    assert latest['mode']=='game'
    assert not any(r['x']<=1280<r['x']+r['width'] and r['y']<=1000<r['y']+r['height']
                   for r in latest['rects']+latest['panel_rects'])
    assert evaluate('document.querySelector("#private-dropdown-fixture").value')=='alternate'
    print('DROPDOWN second select, disabled option and Escape preserved native behavior', flush=True)

    # Long option lists scroll inside the measured menu box. A real
    # End/ArrowUp/Enter sequence must choose the actual current option
    # without altering the original select's size or CSS.
    assert evaluate(r"""(() => {const s=document.querySelector('#private-dropdown-fixture');
      for(let i=0;i<50;i++)s.append(new Option('Tree '+i,'tree-'+i));
      window.__privateSecondStyle=s.getAttribute('style');return true;})()""") is True
    popup_open(second)
    assert evaluate(r"""(() => {const m=document.querySelector('[data-overexile-select-menu]');
      return m.scrollHeight>m.clientHeight&&m.getBoundingClientRect().height<=380;})()""") is True
    keys('End');keys('Up');keys('Return')
    wait_until(lambda: evaluate('window.__privateSecondDropdown==="tree-48"'),
               'Keyboard navigation did not commit the actual scrolled option')
    wait_until(popup_closed,'Keyboard selection retained its menu')
    assert evaluate(r"""(() => {const s=document.querySelector('#private-dropdown-fixture');
      return s.size===0&&s.getAttribute('style')===window.__privateSecondStyle&&s.options.length===53;})()""") is True
    print('DROPDOWN bounded scroll menu and native keyboard navigation passed',flush=True)


try:
    copy_from_external_source(tokens[0])
    script = "window.__overexileStartMode='game';window.__overexileChannel='" + 'b' * 64 + "';\n"
    script += Path('assets/bridge.js').read_text()
    script += '\nwindow.__privatePastes=[];document.addEventListener("paste",e=>{' \
              'if(e.target.matches(' + json.dumps(field) + '))window.__privatePastes.push({' \
              'trusted:e.isTrusted,fixture:' + json.dumps(tokens) + '.includes(e.clipboardData?.getData("text/plain"))});},true);'
    send('init', data_dir=str(root / 'profile'), url='https://app.solvedexile.com/poe2', script=script, planner_only=False)
    send('configure', x=0, y=0, width=2560, height=1440, target_id=game)
    send('show', visible=True)
    wait_until(lambda: loaded and layout is not None and latest.get('tree'), 'Actual planner did not load', 35)
    send('ready', ready=True)
    open_import()
    paste(tokens[0], 1)
    print('CLIPBOARD first trusted disclosure and native paste passed', flush=True)

    foreign = fixture('Private synthetic build source', 600, 400)
    wait_until(lambda: foreign in ids('_NET_CLIENT_LIST_STACKING'), 'Private clipboard source window is missing')
    activate(foreign)
    wait_until(lambda: ids('_NET_ACTIVE_WINDOW') == [foreign] and not native_focus,
               'Private external application did not acquire focus')
    copy_from_external_source(tokens[1])
    click(field)
    wait_until(lambda: native_focus, 'Explicit textarea re-click did not restore native keyboard from another app')
    paste(tokens[1], 2, replace=True)
    print('CLIPBOARD second external copy and trusted native paste passed', flush=True)

    # Exercise ordinary Copy too: replace the selected test field with a
    # new synthetic character, copy it, and verify the private selection.
    keys('Control_L', 'a'); keys('x')
    wait_until(lambda: evaluate('document.querySelector(' + json.dumps(field) + ')?.value==="x"'), 'Test edit not delivered')
    keys('Control_L', 'a'); keys('Control_L', 'c')
    wait_until(lambda: private_clipboard() == 'x', 'Native browser Copy did not update the private selection')
    print('CLIPBOARD trusted native Copy passed', flush=True)

    click('[data-testid="observatory-close"]')
    wait_until(lambda: not rect(toggle), 'Closing import did not return to the planner')
    if rect('[data-testid="first-run-fresh"]'):
        click('[data-testid="first-run-fresh"]')
        # The fresh draft asks for Character setup. Cancel it without
        # importing, analyzing, or saving any real site build.
        def cancel_setup():
            return evaluate(r"""(() => {const b=[...document.querySelectorAll('button')].find(e=>
              e.textContent.trim()==='Cancel'&&e.getBoundingClientRect().width>0);if(!b)return false;
              b.click();return true})()""")
        wait_until(cancel_setup, 'Fresh disposable Character setup did not appear')
    wait_until(lambda: latest and latest.get('tree') and latest.get('mode') == 'game', 'Actual tree layout did not return')
    activate(foreign)
    wait_until(lambda: ids('_NET_ACTIVE_WINDOW') == [foreign] and not native_focus, 'Foreign focus was not restored')
    copy_from_external_source(tokens[2])
    open_import()
    paste(tokens[2], 3, replace=True)
    print('CLIPBOARD repeat import after Tree→Import mode transition passed', flush=True)

    activate(foreign)
    wait_until(lambda: ids('_NET_ACTIVE_WINDOW') == [foreign] and not native_focus,
               'User switching applications did not release native keyboard focus')
    time.sleep(.55)  # past the short pointer handover lifetime
    assert not native_focus and ids('_NET_ACTIVE_WINDOW') == [foreign], 'Stale pointer lease reacquired keyboard focus'
    print('CLIPBOARD foreign focus did not revive the old pointer lease', flush=True)
    dropdowns()
finally:
    try: send('quit')
    except (BrokenPipeError, ValueError): pass
    with lock: host.stdin.close()
    try: host.wait(timeout=8)
    except subprocess.TimeoutExpired: host.kill(); host.wait()
    for process in owners:
        if process.poll() is None: process.terminate()
        process.wait(timeout=5)
    log.close()
    close_display(outer)
    close_display(display)
