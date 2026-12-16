"""Real-site keyboard, clipboard, and planner windows in private KWin."""
import ctypes as C
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time
import tomllib

from PIL import Image, ImageChops, ImageColor, ImageGrab

root = Path(os.environ['OE_TMP'])
package_version = tomllib.loads(Path('Cargo.toml').read_text())['package']['version']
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
select_input = signature(x11, 'XSelectInput', integer, ptr, ulong, C.c_long)
check_window_event = signature(x11, 'XCheckWindowEvent', integer, ptr, ulong, C.c_long, ptr)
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


class ButtonEvent(C.Structure):
    _fields_ = [('type', integer), ('serial', ulong), ('send_event', integer), ('display', ptr),
                ('window', ulong), ('root', ulong), ('subwindow', ulong), ('time', ulong),
                ('x', integer), ('y', integer), ('x_root', integer), ('y_root', integer),
                ('state', C.c_uint), ('button', C.c_uint), ('same_screen', integer)]


class Event(C.Union):
    _fields_ = [('message', ClientMessage), ('button', ButtonEvent), ('pad', C.c_long * 24)]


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


def fixture(title, width, height, states=(), *, dock=False):
    window = create_window(display, desktop_root, 0, 1440-height if dock else 0, width, height,
                           0, 0, 0x201040 if dock else 0x304050)
    store_name(display, window, title.encode())
    if dock:
        kind = ulong(intern('_NET_WM_WINDOW_TYPE_DOCK'))
        change_property(display, window, intern('_NET_WM_WINDOW_TYPE'), 4, 32, 0, C.byref(kind), 1)
    if states:
        values = (ulong * len(states))(*(intern(state) for state in states))
        change_property(display, window, intern('_NET_WM_STATE'), 4, 32, 0, C.cast(values, ptr), len(states))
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


def move_pointer(px, py):
    assert 0 <= px < 2560 and 0 <= py < 1440
    assert motion(outer, -1, xoff + px, yoff + py, 0)
    flush(outer)


def trusted_click(rect):
    x, y, w, h = rect
    move_pointer(round(x + w / 2), round(y + h / 2))
    time.sleep(.08)
    assert button(outer, 1, 1, 0)
    flush(outer); time.sleep(.06)
    assert button(outer, 1, 0, 0)
    flush(outer)


def click_game(x, y):
    # A ButtonPress on this private XWayland window independently confirms
    # delivery through both native overlay surfaces at the requested pixel.
    mask = 1 << 2
    event = Event()
    select_input(display, game, mask)
    while check_window_event(display, game, mask, C.byref(event)):
        pass
    trusted_click((x, y, 0, 0))
    wait_until(lambda: check_window_event(display, game, mask, C.byref(event)),
               f'Native game did not receive the click at {(x, y)}')
    assert (event.button.button, event.button.x_root, event.button.y_root) == (1, x, y)


def keys(*names):
    # Only the verified private outer KWin window sees these real UI keys.
    codes = [keycode(outer, keysym(name.encode())) for name in names]
    assert all(codes)
    for code, pressed in [(c, 1) for c in codes] + [(c, 0) for c in reversed(codes)]:
        assert key(outer, code, pressed, 0)
        flush(outer); time.sleep(.035)


game_states = ['_NET_WM_STATE_FULLSCREEN']
host_env = dict(os.environ, WAYLAND_DEBUG='client')
auth_fixture = None
if os.getenv('OE_TEST_GUIDE_UPDATES'):
    # The live planner provides a disposable device-save workflow for automated browsers.
    host_env['QTWEBENGINE_CHROMIUM_FLAGS'] = (
        host_env.get('QTWEBENGINE_CHROMIUM_FLAGS', '') + ' --enable-automation').strip()
if os.getenv('OE_TEST_AUTH_RETURN'):
    from test_auth_return import exercise as exercise_auth, kwin_windows, local_provider
    auth_fixture, private_env = local_provider(root)
    host_env['QTWEBENGINE_CHROMIUM_FLAGS'] = private_env['QTWEBENGINE_CHROMIUM_FLAGS']
if os.getenv('OE_TEST_PLANNER_WINDOWS') or auth_fixture:
    # An ordinary chooser can receive keys behind an already-raised game.
    # A theme that supplies its own picker also exercises the native lifecycle.
    game_states.append('_NET_WM_STATE_ABOVE')
    host_env['QT_QPA_PLATFORMTHEME'] = os.getenv('OVEREXILE_TEST_DIALOG_THEME', 'gtk3')
if os.getenv('OE_TEST_GAME_PANEL_GUIDES'):
    dock = fixture('Private desktop panel', 2560, 40, dock=True)
    wait_until(lambda: dock in ids('_NET_CLIENT_LIST_STACKING'), 'Desktop panel was not mapped')
game = fixture('Path of Exile 2', 2560, 1440, game_states)
wait_until(lambda: game in ids('_NET_CLIENT_LIST_STACKING'), 'Private fullscreen fixture is missing')
activate(game)
wait_until(lambda: ids('_NET_ACTIVE_WINDOW') == [game], 'Private fullscreen fixture did not activate')
log = (root / 'host.log').open('w')
host = subprocess.Popen([os.environ.get('OVEREXILE_KDE_HOST', 'target/kde-overlay/overexile-kde-host')],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True,
                        env=host_env)
events, lock = queue.Queue(), threading.Lock()
host_actions = []
latest, layout, loaded, native_focus, native_dialog_active = None, None, False, False, False
navigation_count = 0
hotkey_registered = False
accepted_reloads = []


def send(cmd, **args):
    with lock:
        host.stdin.write(json.dumps(dict(cmd=cmd, **args)) + '\n')
        host.stdin.flush()


def reader():
    global latest, layout, loaded, native_focus, native_dialog_active, navigation_count, hotkey_registered
    for line in host.stdout:
        event = json.loads(line)
        if event.get('kind') == 'reload-accepted':
            accepted_reloads.append(event.get('update_token', ''))
        if event.get('kind') == 'navigation':
            navigation_count += 1
            latest = layout = None
            loaded = False
        elif event.get('kind') == 'loaded':
            loaded = True
        elif event.get('kind') == 'focus':
            native_focus = event.get('native') is True
        elif event.get('kind') == 'hotkey-status':
            hotkey_registered = event.get('registered') is True
        elif event.get('kind') == 'native-dialog':
            native_dialog_active = event.get('active') is True
        elif event.get('kind') == 'website' and loaded:
            body = json.loads(event['body'])
            if body.get('type') in ('report-bug', 'close', 'install-update', 'mobalytics-load'):
                host_actions.append(body)
            if body.get('type') == 'snapshot':
                latest = body
                # Forward actual measured regions, as the desktop controller
                # does on every real website mode/dialog transition.
                current = (body['rects'], body['panel_rects'], body['mode'], body.get('guide_frame'), body.get('guide_editing', False), body.get('guide_buttons'), body.get('guide_colors'))
                if current != layout:
                    try: send('regions', rects=current[0], visual_rects=current[1], mode=current[2],
                              guide_frame=current[3], guide_editing=current[4], guide_buttons=current[5], guide_colors=current[6])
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


def click_control(bounds, label):
    previous = None
    def ready():
        nonlocal previous
        current = bounds()
        if not current or not latest:
            previous = None
            return None
        x,y,w,h = current
        cx,cy = x+w/2,y+h/2
        measured = any(r['x'] <= cx < r['x']+r['width'] and r['y'] <= cy < r['y']+r['height']
                       for r in latest['rects'])
        # Portals can mount and animate a frame before their native input
        # region arrives. Only click a settled position inside that region.
        stable = previous is not None and all(abs(a-b)<.5 for a,b in zip(previous,current))
        previous = current
        return current if measured and stable else None
    trusted_click(wait_until(ready, f'Missing native input region for {label}'))


def click(selector):
    click_control(lambda: rect(selector), selector)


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


def mobalytics_import():
    import base64
    import xml.etree.ElementTree as ET
    import zlib

    open_import()
    click(toggle)  # start with the site's built-in importer closed
    click('[data-overexile-guide] summary')
    url = '#overexile-guide-url'
    load = '[data-overexile-guide-load]'
    status = '[data-overexile-guide] [role=status]'
    click(load)
    wait_until(lambda: 'guide URL' in evaluate('document.querySelector(' + json.dumps(status) + ').textContent'),
               'A missing guide URL did not show an inline validation message')
    click(url)
    guide_url = 'https://mobalytics.gg/poe-2/profile/p4wnyhof/builds/plant-druid-perfected'
    copy_from_external_source(guide_url)
    keys('Control_L', 'v')
    click(load)
    wait_until(lambda: len(host_actions) == 1, 'Load guide did not reach the native controller')
    action = host_actions[-1]
    assert action['url'] == guide_url and action['type'] == 'mobalytics-load'

    def reply(payload):
        evaluate('window.__overexile.receiveMobalytics(' + json.dumps(payload) + ')')
    reply({'request':'stale', 'error':'stale response'})
    assert rect(load) and evaluate('document.querySelector(' + json.dumps(load) + ').disabled')
    reply({'request':action['request'], 'error':'Guide temporarily unavailable'})
    wait_until(lambda: 'temporarily unavailable' in evaluate('document.querySelector(' + json.dumps(status) + ').textContent'),
               'A failed request did not display the provider error')
    click(load)
    wait_until(lambda: len(host_actions) == 2, 'Retry did not reach the native controller')
    assert host_actions[-1]['request'] != action['request']
    if source := os.getenv('OVEREXILE_TEST_GUIDE_FIXTURE'):
        guide = json.loads(Path(source).read_text())
    else:
        code = Path('tests/fixtures/planner-file-import.txt').read_text().strip()
        guide = {'title':'Private guide', 'selected':0, 'variants':[
            {'name':'Leveling', 'code':code}, {'name':'Endgame', 'code':code}]}
        if os.getenv('OE_TEST_MOBALYTICS_GUIDE') == 'full':
            xml = Path('tests/fixtures/full-guide.xml').read_bytes()
            guide['fullGuide'] = {'name':'Campaign guide', 'code':base64.urlsafe_b64encode(zlib.compress(xml)).decode()}
    reply(dict(guide, request=host_actions[-1]['request']))
    if os.getenv('OE_TEST_MOBALYTICS_GUIDE') == 'full':
        raw=guide['fullGuide']['code']
        full=ET.fromstring(zlib.decompress(base64.urlsafe_b64decode(raw+'===')))
        specs=full.findall('./Tree/Spec')
        labels=[spec.get('title') for spec in specs]
        assert len(labels)>1 and all(labels)
        selected=int(full.find('Tree').get('activeSpec','1'))-1
        click('[data-overexile-guide-full]')
        picker='[data-testid="build-loadout-name"]'
        wait_until(lambda: rect(picker) and labels[selected] in evaluate(
            'document.querySelector('+json.dumps(picker)+').textContent'), 'Full guide did not select its active loadout',30)
        click(picker)
        options=evaluate("""[...document.querySelectorAll('[data-testid^="build-loadout-option-exact:"]')]
          .filter(e=>e.getBoundingClientRect().width).map(e=>e.dataset.testid.slice('build-loadout-option-exact:'.length))""")
        assert options==labels,(options,labels)
        target=0 if selected else len(labels)-1
        click('[data-testid='+json.dumps('build-loadout-option-exact:'+labels[target],ensure_ascii=False)+']')
        wait_until(lambda: labels[target] in evaluate('document.querySelector('+json.dumps(picker)+').textContent'),
                   'Changing the imported loadout did not update the planner')
        print('FULL GUIDE imported one build with',len(labels),'selectable loadouts',flush=True)
        return
    variant = '#overexile-guide-variant'
    wait_until(lambda: rect(variant), 'Published guide variants did not appear')
    click(variant)
    last = len(guide['variants']) - 1
    click('[data-overexile-option-index="' + str(last) + '"]')
    wait_until(lambda: evaluate('document.querySelector("#overexile-guide-variant").selectedIndex') == last,
               'Chosen guide variant did not stick')
    private_screenshot().save(root / 'qa-mobalytics-import.png')
    raw = guide['variants'][last]['code']
    xml = ET.fromstring(zlib.decompress(base64.urlsafe_b64decode(raw + '===')))
    spec = xml.find('./Tree/Spec')
    nodes = {int(v) for v in spec.attrib['nodes'].split(',') if v}
    click('[data-overexile-guide-create]')
    wait_until(lambda: latest and latest.get('build') and
               len(nodes.intersection(latest['build'].get('nodes', []))) >= max(1,len(nodes)//2),
               'The selected variant did not become a new Solved Exile build', 30)
    print('MOBALYTICS imported', guide['title'], guide['variants'][last]['name'],
          'with', len(latest['build']['nodes']), 'allocated passives', flush=True)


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
    box=(round(x)+2,round(y)+2,round(x+w)-2,round(y+h)-2)
    def painted():
        delta=ImageChops.difference(before.crop(box),private_screenshot().crop(box))
        peak=ImageChops.lighter(ImageChops.lighter(delta.getchannel('R'),delta.getchannel('G')),delta.getchannel('B'))
        return sum(peak.histogram()[13:])>(w-4)*(h-4)*.15
    wait_until(painted,f'Menu pixels were not composed: {selector}')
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


def planner_windows():
    # The actual File button opens a native Qt window. A layer-shell
    # overlay must give that window both visible pixels and input, then
    # restore the same document after cancellation.
    upload = '[data-testid="build-import-upload"]'
    game_color = (48, 64, 80)

    def visible_chooser():
        # The private output contains only the solid game and the chooser.
        # Check both, since a hidden chooser can still own the keyboard.
        frame = private_screenshot()
        sample = frame.resize((160, 90), Image.Resampling.NEAREST)
        colors = {color: count for count, color in sample.getcolors(160 * 90)}
        background = colors.get(game_color, 0) / (160 * 90)
        if .5 < background < .99 and len(colors) > 8:
            return frame

    open_import()
    wait_until(lambda: rect(upload), 'Real File button not visible')
    assert evaluate(r"""(() => {
      const input='[data-testid="build-import-file-input"]';
      window.__privateFiles=[];
      window.__privateFileCancelled=false;
      document.addEventListener('cancel',e=>{
        if(e.target.matches(input))window.__privateFileCancelled=e.isTrusted && e.target.files.length===0;
      },true);
      document.addEventListener('change',e=>{
        if(e.target.matches(input))
          window.__privateFiles.push({trusted:e.isTrusted,files:[...e.target.files].map(f=>[f.name,f.size])});
      },true);return true;
    })()""") is True
    time.sleep(.5)
    before = private_screenshot()
    before.save(root / 'qa-import-before.png')
    click(upload)
    wait_until(lambda: native_dialog_active, 'Native file chooser opened behind the layer-shell overlay')
    wait_until(lambda: not native_focus, 'File chooser did not release the browser keyboard seat')
    opened = wait_until(visible_chooser, 'Fullscreen game covered the file chooser')
    opened.save(root / 'qa-file-chooser.png')
    assert opened.getpixel((50,500)) != before.getpixel((50,500)), 'File picker did not suspend the overlay crops'
    keys('Escape')
    wait_until(lambda: not native_dialog_active, 'Cancel did not close the native file chooser')
    wait_until(lambda: evaluate('window.__privateFileCancelled && !window.__privateFiles.length'),
               'Cancel did not reach the same empty file input')
    wait_until(lambda: rect(upload), 'File chooser closed but import controls did not return')
    time.sleep(.4)
    private_screenshot().save(root / 'qa-import-restored.png')
    print('WINDOWS real File chooser cancel restored the import sheet', flush=True)
    click(field)
    wait_until(lambda: native_focus, 'File cancel stranded browser keyboard focus; active X11 window ' +
               str(ids('_NET_ACTIVE_WINDOW')))
    copy_from_external_source(tokens[0])
    keys('Control_L', 'v')
    wait_until(lambda: evaluate('document.querySelector(' + json.dumps(field) + ')?.value===' +
                               json.dumps(tokens[0])), 'Copy/paste did not recover after File cancel')
    keys('Control_L', 'a')
    keys('BackSpace')

    # The exported fixture is a disposable two-level Ranger with one
    # allocated travel-side passive. The PoB code uses a .txt extension;
    # .build is reserved by the site for the official game's build format.
    fixture_path = root / 'home' / 'qa-ranger.txt'
    fixture_path.write_bytes(Path('tests/fixtures/planner-file-import.txt').read_bytes())
    click(upload)
    wait_until(lambda: native_dialog_active, 'File chooser did not reopen')
    wait_until(lambda: not native_focus, 'Reopened file chooser did not receive native focus')
    wait_until(visible_chooser, 'Fullscreen game covered the reopened file chooser')
    # Use the real chooser's editable location, not a DOM file assignment
    # or an artificial input event. The selection stays in the private HOME.
    keys('Control_L', 'l')
    copy_from_external_source(str(fixture_path))
    keys('Control_L', 'v')
    keys('Return')
    wait_until(lambda: not native_dialog_active, 'File chooser did not accept the selected file')
    expected = [{'trusted': True, 'files': [[fixture_path.name, fixture_path.stat().st_size]]}]
    wait_until(lambda: evaluate('window.__privateFiles') == expected, 'The actual file input did not receive the file')
    # Both planner tree versions report the imported travel passive. The newer
    # renderer also includes the Ranger's starting node in its selection.
    wait_until(lambda: latest and latest.get('mode') == 'game' and
               set((latest.get('build') or {}).get('nodes', [])) in ({56651}, {50459, 56651}),
               'Imported file did not load its calculated passive selection', 25)
    print('WINDOWS native File chooser imported a real disposable build and restored its guidance', flush=True)

    def testid(name):
        return '[data-testid=' + json.dumps(name) + ']'

    def control(name):
        click(testid(name))

    def button_label(label, parent='body'):
        return evaluate(r"""(() => {
          for(const e of document.querySelectorAll(PARENT+' button')){
            if(e.textContent.trim()!==LABEL||e.disabled)continue;
            const r=e.getBoundingClientRect();
            if(r.width&&r.height&&e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)))
              return [r.x,r.y,r.width,r.height];
          }return null;
        })()""".replace('PARENT', json.dumps(parent)).replace('LABEL', json.dumps(label)))

    def click_label(label, parent='body'):
        click_control(lambda: button_label(label, parent), label)

    def actual(label, stage_sample=False):
        try:
            wait_until(lambda: latest and latest.get('mode') == 'game' and latest.get('tree'),
                       f'{label}: Actual allocation did not return', 15)
            center = (1100, 820, 1450, 1120)
            if stage_sample:
                x, y, width, height = evaluate("""(() => {
                  const r=document.querySelector('[data-testid=tree-input-surface]').getBoundingClientRect();
                  return [r.x,r.y,r.width,r.height]
                })()""")
                cx, cy = round(x + width / 2), round(y + height / 2)
                center = (cx - 30, cy - 30, cx + 30, cy + 30)
                assert not any(r['x'] <= cx < r['x']+r['width'] and r['y'] <= cy < r['y']+r['height']
                               for r in latest['rects']), f'{label}: tree center intercepted game input'
            game_patch = Image.new('RGB', (center[2]-center[0], center[3]-center[1]), game_color)
            wait_until(lambda: ImageChops.difference(private_screenshot().crop(center), game_patch).getbbox() is None,
                       f'{label}: stale website pixels remained over the actual tree', 10)
        except AssertionError:
            print('WINDOWS layout diagnostic', label, evaluate(r"""(() => ({
              mode:document.documentElement.dataset.overexileMode,
              workstation:document.querySelector('.desk-shell')?.dataset.ws,
              tab:document.querySelector('main.desk-work')?.dataset.deskTab,
              canvas:!!document.querySelector('canvas[data-tree-stage="passive"]'),
              treeToggle:document.querySelector('[data-overexile-mode-switch]')?.textContent,
              dialogs:[...document.querySelectorAll('[role=dialog]')].filter(e=>e.getBoundingClientRect().width>0).map(e=>e.dataset.testid)
            }))()"""), flush=True)
            private_screenshot().save(root / 'qa-layout-failure.png')
            raise

    def escape_dialog():
        wait_until(lambda: native_focus, 'Explicit dialog click did not acquire native keyboard focus')
        keys('Escape')

    def full(label, tree=None):
        wait_until(lambda: latest and latest.get('mode') == 'planner' and latest.get('interactive') and
                   (tree is None or latest.get('tree') == tree) and
                   latest.get('panel_rects') == [{'x': 0, 'y': 0, 'width': 2560, 'height': 1440}],
                   f'{label}: the full interactive planner was not reported', 15)
        wait_until(lambda: private_screenshot().getpixel((1280, 950)) != game_color,
                   f'{label}: its planner pixels were not presented')

    actual('File import')
    private_screenshot().save(root / 'qa-import-loaded.png')
    def switch_appearance(selector):
        return evaluate("""(() => {
          const control=document.querySelector(SELECTOR);
          const track=control?.querySelector('.se-switch-glyph') || control;
          const thumb=track?.firstElementChild;
          if (!thumb) return null;
          const styles=e=>{
            const s=getComputedStyle(e);
            return [s.width,s.height,s.borderTopLeftRadius,s.backgroundColor,s.boxShadow];
          };
          return [styles(track),getComputedStyle(track).borderTopColor,styles(thumb),
                  Math.round(thumb.getBoundingClientRect().left-track.getBoundingClientRect().left)];
        })()""".replace('SELECTOR',json.dumps(selector)))
    tree_switch='[data-overexile-mode-switch]'
    # Compare against the site's shared switch without rendering thousands of
    # unrelated Config preview rows in the software-rendered test compositor.
    site_switch='[data-testid="config-changed-toggle"]'
    game_switch=wait_until(lambda:switch_appearance(tree_switch),'Missing Game tree switch glyph')
    assert evaluate("""(() => {
      const controls=document.querySelectorAll('[data-overexile-mode-switch]');
      return controls.length===1 && controls[0].matches('button[role=switch][aria-checked=true]') &&
        controls[0].textContent==='Game tree' && !document.querySelector('[data-overexile-trigger]');
    })()"""), 'Overlay did not start with a single checked Game tree switch'
    click('[data-overexile-mode-switch]')
    full('Tree toggle pointer activation',tree=True)
    assert evaluate('document.activeElement?.matches("[data-overexile-mode-switch][aria-checked=false]")')
    keys('space')
    actual('Tree toggle keyboard activation')
    print('WINDOWS one Game tree switch, native pointer to Planner and Space back to Game tree passed',flush=True)

    version = '[data-overexile-version]'
    def version_in_strip(compact=False):
        return evaluate(r"""(() => {
          const button=document.querySelector('[data-overexile-version]');
          const banner=document.querySelector('[data-testid="ptr-promo-banner"],[data-testid="ptr-active-banner"]');
          if(!button||button.textContent!==LABEL||button.parentElement.closest('button,a')||
             document.querySelectorAll('[data-overexile-version]').length!==1) return false;
          const r=button.getBoundingClientRect();
          if(!button.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))) return false;
          if(!banner) return !COMPACT && button.dataset.overexileVersion==='toolbar' && !!button.closest('header');
          const b=banner.getBoundingClientRect();
          return r.x>innerWidth*.7 && b.top<=r.y+r.height/2 && r.y+r.height/2<=b.bottom &&
            (COMPACT?b.right<=r.x+1:banner.contains(button));
        })()""".replace('LABEL',json.dumps('OverExile v'+package_version)).replace('COMPACT',json.dumps(compact)))
    wait_until(version_in_strip, 'Running package version missing from the upper-right controls')
    click(version)
    full('Version shortcut opened Config',tree=False)
    wait_until(lambda:evaluate('document.activeElement?.id')=='overexile-options','Version shortcut did not open the Config section')
    assert evaluate("""(() => {
      const card=document.getElementById('overexile-options');
      return !card.querySelector('[data-overexile-legend]') &&
        [...card.querySelectorAll('[data-overexile-color-row] > label')].map(e=>e.textContent).join('|')===
        'Needs allocation|Incorrect allocation|Allocated|Search matches';
    })()"""), 'Config should show the four labeled highlight colors once'
    assert evaluate("""(() => {
      const card=document.querySelector('[data-overexile-control]'), link=document.querySelector('[data-overexile-config-link]');
      const notes=card.previousElementSibling;
      return notes?.dataset.browseAnchor==='notes' && card.nextElementSibling?.dataset.browseAnchor==='party' &&
        link.previousElementSibling?.dataset.testid==='config-index-notes' && link.nextElementSibling?.dataset.testid==='config-index-party' &&
        card.getBoundingClientRect().top>=notes.getBoundingClientRect().bottom &&
        Array.from(card.querySelectorAll('[data-overexile-actions] button'),b=>b.textContent).join('|')==='Show allocated|Reset colors|Report bug';
    })()"""), 'OverExile settings or their index entry were misplaced, or the action list was incorrect'
    wait_until(lambda:switch_appearance(tree_switch)==switch_appearance(site_switch),
               'Planner switch does not match the SolvedExile switch in its off state')
    click(site_switch)
    wait_until(lambda:switch_appearance(site_switch)==game_switch,
               'Game tree switch does not match the SolvedExile switch in its on state')
    click(site_switch)
    def selected_config(section):
        return evaluate("""(() => {
          const nav=document.querySelector('[data-testid=config-section-index]');
          const chapter=document.querySelector('[data-testid=config-chapter]');
          const rows=nav.querySelectorAll('[aria-current=true]'),cards=chapter.querySelectorAll(':scope > [data-section-active=true]');
          const own=SECTION==='overexile';
          const link=nav.querySelector(own?'[data-overexile-config-link]':'[data-testid=config-index-'+SECTION+']');
          const card=chapter.querySelector(own?'[data-overexile-control]':'[data-browse-anchor='+SECTION+']');
          const panel=own?card:card?.querySelector('[data-config-section]');
          if(rows.length!==1 || cards.length!==1 || rows[0]!==link || cards[0]!==card || !panel) return null;
          const s=getComputedStyle(link), p=getComputedStyle(panel);
          const heading=getComputedStyle(panel.querySelector(own?'h3':'[data-testid=config-toggle-'+SECTION+']'));
          return {row:[s.backgroundColor,s.color,s.fontWeight],card:[p.borderTopColor,heading.backgroundColor,heading.boxShadow],
            glow:panel.hasAttribute('data-se-arrival') && p.animationName==='se-arrival'};
        })()""".replace('SECTION',json.dumps(section)))

    click('[data-testid=config-index-notes]')
    native_selection=wait_until(lambda:(s:=selected_config('notes')) and s['glow'] and s,
                                'Notes did not receive its usual section and index highlights')
    click('[data-overexile-config-link]')
    wait_until(lambda:selected_config('overexile')==native_selection,'OverExile did not receive the same card and sidebar highlights as Notes')
    wait_until(lambda:evaluate('document.activeElement?.id')=='overexile-options','OverExile index shortcut did not focus its card')
    selected_fill=ImageColor.getrgb(native_selection['row'][0])
    def painted_highlight():
        row=rect('[data-overexile-config-link]')
        card=rect('[data-overexile-control]')
        if not row or not card: return None
        x,y,w,h=row
        frame=private_screenshot()
        if frame.getpixel((round(x+w-12),round(y+h/2)))!=selected_fill: return None
        x,y,w,h=card
        edge=frame.getpixel((round(x+w+1),round(y+h/2)))
        backdrop=frame.getpixel((round(x+w+32),round(y+h/2)))
        if max(abs(a-b) for a,b in zip(edge,backdrop))>40: return frame
    wait_until(painted_highlight,'The compositor did not paint the selected sidebar row and card glow together').save(root/'qa-config-highlight.png')
    wait_until(lambda:(s:=selected_config('overexile')) and not s['glow'],'OverExile arrival glow did not finish with the row still selected')
    evaluate("document.querySelector('[data-overexile-config-link]').focus()")
    keys('Return')
    wait_until(lambda:selected_config('overexile')==native_selection,'Reactivating OverExile with Enter did not replay its highlight')
    click('[data-testid=config-index-notes]')
    wait_until(lambda:selected_config('notes')==native_selection,'Selecting Notes again did not restore its section and sidebar highlights')
    click('#overexile-config-title')
    wait_until(lambda:selected_config('overexile')==native_selection,'Clicking the OverExile heading did not select its sidebar entry')
    assert evaluate("""(() => {
      for (let e=document.querySelector('[data-overexile-control]').parentElement;e;e=e.parentElement) {
        if (!['auto','scroll'].includes(getComputedStyle(e).overflowY) || e.scrollHeight<=e.clientHeight+2) continue;
        const old=e.scrollTop;e.scrollTo({top:old>2?0:e.scrollHeight,behavior:'instant'});
        return Math.abs(e.scrollTop-old)>2;
      }
      return false;
    })()"""), 'The test Config chapter did not scroll'
    wait_until(lambda:evaluate("""(() => {
      const current=document.querySelectorAll('[data-testid=config-section-index] [aria-current=true]');
      return current.length===1 && !current[0].hasAttribute('data-overexile-config-link') &&
        !document.querySelector('[data-overexile-control]:is([data-section-active],[data-se-arrival])');
    })()"""),'Scrolling away did not return the current section to SolvedExile')
    click(version)
    wait_until(lambda:selected_config('overexile')==native_selection,'The version shortcut did not highlight the card and sidebar')
    print('WINDOWS exclusive Config highlights, native card and row styles, keyboard replay, scroll and navigation handoff passed',flush=True)
    print('WINDOWS settings and index directly below Notes, remaining actions, both square switch states match SolvedExile',flush=True)
    click('[data-overexile-mode-switch][aria-checked=false]')
    actual('Version shortcut')
    if rect(testid('ptr-banner-toggle')):
        control('ptr-banner-toggle')
        wait_until(lambda:version_in_strip(True), 'Collapsed revision banner covered the version shortcut')
        control('ptr-promo-banner')
        wait_until(version_in_strip, 'Expanding the revision strip lost or duplicated the version button')
    print(f'WINDOWS OverExile v{package_version} version shortcut opened Config',flush=True)
    # Discover the site's real enabled navigation tabs, including Allies
    # if the current fixture supports it. Every return to Tree must clear
    # the old planner texture, not just change its DOM visibility.
    tabs = evaluate(r"""[...document.querySelectorAll('header:is([data-testid=desk-toolbar],.desk-toolbar) button[role="tab"][data-desk-view]')]
      .filter(e=>!e.disabled&&e.getBoundingClientRect().width>0).map(e=>e.dataset.deskView)""")
    assert {'home', 'tree', 'items', 'skills', 'config', 'calcs', 'trade', 'compare'}.issubset(tabs), tabs
    for view in tabs:
        if view == 'tree':
            continue
        click('header:is([data-testid=desk-toolbar],.desk-toolbar) [data-desk-view=' + json.dumps(view) + ']')
        wait_until(lambda: evaluate('document.querySelector("main.desk-work")?.dataset.deskTab') == view,
                   f'{view}: the real tab did not activate')
        full(view, tree=False)
        if view == 'config':
            click('[data-overexile-config-link]')
            wait_until(lambda: evaluate('document.activeElement?.id') == 'overexile-options',
                       'The native Config tab did not expose the OverExile section')
        click('header:is([data-testid=desk-toolbar],.desk-toolbar) [data-desk-view="tree"]')
        actual(view)
        print(f'WINDOWS {view} tab and clean return to Tree passed', flush=True)

    # Atlas is a different website-owned tree. Never project the game's
    # character passives over it or leave a fresh Atlas load unready.
    control('tree-mode-atlas')
    full('Atlas', tree=False)
    control('tree-mode-passives')
    actual('Atlas')

    for opener, surface in [
        ('character-readout', testid('character-setup-modal')),
        ('desk-search', testid('desk-palette')),
        ('desk-share-button', testid('share-popover')),
        ('desk-menu-button', testid('desk-menu')),
        ('sidebar-selected-skill-select', testid('sidebar-selected-skill-select-list')),
        ('desk-save', testid('save-build-dialog')),
    ]:
        control(opener)
        wait_until(lambda: rect(surface), f'{opener}: real dialog did not open')
        if opener == 'sidebar-selected-skill-select':
            actual(opener)
            x, y, width, height = rect(surface)
            assert any(r['x'] <= x + width/2 < r['x'] + r['width'] and
                       r['y'] <= y + height/2 < r['y'] + r['height'] for r in latest['rects']), 'Skill menu lost native input'
        else:
            full(opener)
        if opener == 'desk-share-button':
            click_label('More export options', surface)
            full('More export options')
        escape_dialog()
        wait_until(lambda: not rect(surface), f'{opener}: Escape did not close the dialog')
        actual(opener)
        print(f'WINDOWS {opener} dialog and restoration passed', flush=True)

    control('build-loadout-name')
    wait_until(lambda: button_label('Manage loadouts'), 'Loadout menu did not display')
    click_label('Manage loadouts')
    full('Manage loadouts')
    escape_dialog()
    actual('Manage loadouts')

    control('account-menu-button')
    full('Settings')
    wait_until(lambda: rect(testid('settings-nav-appearance')), 'Settings navigation did not load')
    sections = evaluate(r"""[...document.querySelectorAll('button[data-testid^="settings-nav-"]')]
      .filter(b=>!b.disabled&&b.getBoundingClientRect().width).map(b=>b.dataset.testid)""")
    assert {'settings-nav-appearance','settings-nav-language','settings-nav-general',
            'settings-nav-shortcuts','settings-nav-help'}.issubset(sections), sections
    for section in [item for item in sections if item != 'settings-nav-appearance'] + ['settings-nav-appearance']:
        control(section)
        wait_until(lambda: evaluate('document.querySelector(' + json.dumps(testid(section)) +
                                    ')?.getAttribute("aria-current")') == 'page', 'Settings did not select ' + section)
        full(section)
    print('WINDOWS settings sections:', ', '.join(sections), flush=True)
    # The alternate looks use their own toolbar or docked Tree tile.
    control('settings-look-mode-light')
    control('settings-look-mode-dark')
    control('settings-look-classic')
    control('settings-sheet-close')
    actual('Classic look')
    control('account-menu-button')
    full('Classic settings')
    control('settings-look-nostalgia')
    control('settings-sheet-close')
    actual('Nostalgia', stage_sample=True)
    enabled_switch = 'button[role=switch][data-overexile-mode-switch]:enabled[aria-checked=true]'
    assert rect(enabled_switch) and latest.get('build'), 'Nostalgia lost its switch or active build'
    assert rect(testid('pob-tree-bar')), 'Nostalgia tree controls were hidden'
    assert evaluate(r"""(() => {
      const p=document.querySelector('[data-testid=pob-game-poe1]');
      return p?.getAttribute('aria-disabled')==='true'&&!p.hasAttribute('href');
    })()""") is True
    control('pob-options')
    full('Nostalgia settings')
    control('settings-look-workstation')
    control('settings-sheet-close')
    actual('Workstation', stage_sample=True)
    assert rect(enabled_switch) and latest.get('build'), 'Workstation lost its switch or active build'
    wait_until(lambda: rect('[data-testid="ws-dock"] button[role="tab"]'),
               'Docked Workstation panels were not accessible')
    control('account-menu-button')
    full('Workstation settings')
    control('settings-look-classic')
    wait_until(lambda: evaluate("document.querySelector('.desk-shell')?.dataset.ws !== 'true'"),
               'Classic look did not replace the workstation dock')
    control('settings-sheet-close')
    click('header:is([data-testid=desk-toolbar],.desk-toolbar) [data-desk-view="tree"]')
    actual('Website settings')
    print('WINDOWS all Settings sections and Classic/Nostalgia/Workstation layouts passed', flush=True)

    # The public guest planner gates bulk library imports behind sign-in.
    # Exercise that genuine UI without borrowing the user's account or
    # bypassing the gate. If the guest UI allows a native chooser, cancel it.
    control('desk-builds-button')
    full('Builds')
    control('browse-place-builds')
    full('My builds')
    control('browse-place-library')
    full('Library')
    def library_locked():
        return evaluate("""(() => {
          const poe1=document.querySelector('[data-testid=library-build-game-poe1]');
          const poe2=document.querySelector('[data-testid=library-build-game-poe2]');
          return poe1?.disabled && !poe2?.disabled && poe2?.getAttribute('aria-pressed')==='true';
        })()""")
    wait_until(library_locked, 'Library did not select and lock PoE2')
    trusted_click(wait_until(lambda: rect(testid('library-build-game-poe1')), 'Missing PoE1 filter'))
    assert library_locked()
    control('builds-import')
    for action in ('folder-import-choose', 'folder-import-files'):
        folder_toggle = testid('folder-import-toggle')
        wait_until(lambda: rect(folder_toggle), 'Missing folder import section')
        if evaluate("document.querySelector(" + json.dumps(folder_toggle) + ").getAttribute('aria-expanded')") == 'false':
            control('folder-import-toggle')
        control(action)
        wait_until(lambda: native_dialog_active or rect(testid('signin-poe')),
                   'Bulk import did not present its chooser or sign-in sheet')
        if native_dialog_active:
            keys('Escape')
            wait_until(lambda: not native_dialog_active, 'Bulk import chooser did not cancel')
        else:
            full('Bulk import sign-in')
            escape_dialog()
            wait_until(lambda: not rect(testid('signin-poe')), 'Bulk import sign-in did not cancel')
        if not rect(testid('observatory-close')):
            control('desk-builds-button')
            control('builds-import')
        full('Bulk import returned')
    control('observatory-close')
    actual('Build library')
    print('WINDOWS My builds, Library, Import, folder and ZIP/XML entry windows passed', flush=True)

    for name in ('history', 'notes', 'inspector'):
        selector = testid('desk-rp-tab-' + name)
        click(selector)
        wait_until(lambda: evaluate('document.querySelector(' + json.dumps(selector) +
                                   ')?.getAttribute("aria-selected")') == 'true',
                   f'Inspector {name} did not activate')
        actual(name)

    for name in ('set-1', 'set-2', 'all'):
        control('tree-alloc-mode-' + name)
        actual('Weapon set ' + name)
    control('node-power-toggle')
    wait_until(lambda: latest and latest.get('node_power'), 'Node power did not enable')
    for metric in ('defence', 'both', 'dps'):
        control('node-power-mode-' + metric)
        wait_until(lambda: latest and json.loads(latest.get('node_power_key') or '[""]')[0] == metric,
                   'Node power did not publish ' + metric)
        actual('Node power ' + metric)
    control('node-power-toggle')
    wait_until(lambda: latest and not latest.get('node_power'), 'Node power did not disable')

    search = '#tabpanel-tree input[aria-label="Search passive tree nodes"]'
    if not rect(search):
        search = '#tabpanel-tree input[placeholder*="Search nodes" i]'
    click(search)
    wait_until(lambda: native_focus, 'Passive search field did not receive native keyboard focus')
    copy_from_external_source('life')
    keys('Control_L', 'v')
    wait_until(lambda: latest and latest.get('search_query') == 'life',
               'Passive-tree search did not reach the overlay')
    keys('Control_L', 'a')
    keys('BackSpace')
    wait_until(lambda: latest and not latest.get('search_query'), 'Passive-tree search did not clear')

    control('desk-toggle-inspector')
    wait_until(lambda: rect('[data-overexile-tools-inset]'), 'Collapsed inspector did not preserve the native UI offset')
    control('desk-toggle-inspector')
    control('desk-toggle-side')
    control('desk-toggle-side')
    actual('Sidebar collapse and restore')

    def open_config():
        click('[data-overexile-version]')
        full('OverExile Config', tree=False)
        wait_until(lambda: evaluate('document.activeElement?.id') == 'overexile-options',
                   'OverExile did not jump to its section in Config')
        assert rect('[data-overexile-control] [data-overexile-show-allocated]')

    def enter_color(key, value):
        selector = '[data-overexile-color=' + json.dumps(key) + ']'
        click(selector)
        keys('Control_L', 'a')
        copy_from_external_source(value)
        keys('Control_L', 'v')
        keys('Return')

    def wait_palette(expected):
        wait_until(lambda: latest and latest.get('highlight_colors') == expected,
                   'Native snapshot did not receive ' + str(expected))

    defaults = {'missing':'#00e5ff','incorrect':'#ff3545','completed':'#68b8c4','search':'#ff6767'}
    palette = defaults.copy()
    open_config()
    click('[data-overexile-show-allocated]')
    wait_until(lambda: latest and latest.get('show_allocated'), 'Show allocated did not enable')
    click('[data-overexile-show-allocated]')
    wait_until(lambda: latest and not latest.get('show_allocated'), 'Show allocated did not disable')
    for key,color in {'missing':'#123456','incorrect':'#9865ab','completed':'#439876','search':'#cdab45'}.items():
        enter_color(key, color.upper())
        palette[key]=color
        wait_palette(palette)
    enter_color('missing', '#GGGGGG')
    assert evaluate('document.querySelector("[data-overexile-color=missing]").value') == palette['missing']
    wait_palette(palette)
    click('[data-overexile-swatch=incorrect]')
    slider = 'input[type=range][aria-label="Incorrect allocation red"]'
    click(slider)
    keys('End')
    palette['incorrect']='#ff65ab'
    wait_palette(palette)
    click('[data-overexile-swatch=incorrect]')
    wait_until(lambda: not rect(slider), 'RGB editor did not close before using another setting')
    click('[data-overexile-report-bug]')
    wait_until(lambda: any(a['type']=='report-bug' for a in host_actions), 'Report bug did not reach the host')
    def painted_settings():
        bounds = rect('[data-overexile-swatch=missing] span')
        if bounds:
            x,y,w,h = bounds
            frame = private_screenshot()
            if frame.getpixel((round(x+w/2),round(y+h/2))) == (0x12,0x34,0x56):
                return frame
    wait_until(painted_settings, 'Custom Config swatch did not paint').save(root / 'qa-overexile-config.png')
    # Test the capability request at the host boundary; this host has no updater.
    assert evaluate('window.__overexile.setUpdateReady("9.9.9","c".repeat(64))')
    click('[data-overexile-reload][data-overexile-update-ready]')
    wait_until(lambda: any(a['type']=='install-update' and a.get('token')=='c'*64 for a in host_actions),
               'Ready update button did not send the matching request')
    assert evaluate('window.__overexile.setUpdateReady(null,null)')
    click('[data-overexile-mode-switch][aria-checked=false]')
    actual('Game tree from Config')
    click('[data-overexile-mode-switch][aria-checked=true]')
    full('Planner toggle', tree=True)
    click('header:is([data-testid=desk-toolbar],.desk-toolbar) [data-desk-view="items"]')
    full('Items', tree=False)
    click('[data-overexile-mode-switch][aria-checked=false]')
    actual('Items to Game tree')
    control('tree-mode-atlas')
    full('Atlas', tree=False)
    click('[data-overexile-mode-switch][aria-checked=false]')
    actual('Atlas to Game tree')
    send('script',script="window.__overexile.setMode('collapsed')")
    wait_until(lambda: latest and latest.get('mode') == 'collapsed', 'Native collapse did not hide the overlay')
    click('[data-overexile-restore]')
    actual('Restore overlay')
    # Reload the same disposable profile to check storage and a fresh React mount.
    click('[data-overexile-mode-switch][aria-checked=true]')
    full('Explicit Planner choice before reloading the overlay', tree=True)
    prior_document = navigation_count
    send('script', script='location.reload()')
    wait_until(lambda: navigation_count > prior_document and loaded and latest and
               latest.get('mode')=='game' and latest.get('highlight_colors')==palette,
               'Selected colors did not survive reload',35)
    wait_until(lambda: evaluate('document.readyState==="complete" && !!document.querySelector("[data-overexile-version]")'),
               'Reloaded planner did not hydrate', 20)
    send('ready',ready=True)
    open_config()
    wait_palette(palette)
    click('[data-overexile-reset-colors]')
    wait_palette(defaults)
    click('[data-overexile-mode-switch][aria-checked=false]')
    actual('Restore default colors and return')
    print('WINDOWS toolbar tree switch, Config, four colors, RGB sliders, persistence, defaults, Report bug, update request and collapse/restore passed',flush=True)
    # Cancel the real new-build dialog; this never saves over a library row.
    control('desk-new-build-button')
    full('New build')
    escape_dialog()
    actual('New build')
    print('WINDOWS inspector, weapon sets, node power modes, search, planning, hide/restore, New build passed', flush=True)


try:
    if auth_fixture:
        send('init', data_dir=str(root / 'profile'), url='https://app.solvedexile.com/poe2', script='', planner_only=False)
        send('configure', x=0, y=0, width=2560, height=1440, target_id=game)
        send('show', visible=True)
        wait_until(lambda: loaded, 'Local planner did not load', 25)
        def show_auth_planner():
            send('ready', ready=True)
            send('regions', mode='planner', rects=[{'x':0,'y':0,'width':2560,'height':1440}])
        show_auth_planner()
        exercise_auth(evaluate, wait_until, kwin_windows(root, host.pid),
                      lambda x,y: trusted_click((x-1,y-1,2,2)), show_auth_planner,
                      send, lambda: list(accepted_reloads))
        raise SystemExit(0)
    script = "window.__overexileStartMode='game';window.__overexileChannel='" + 'b' * 64 + "';\n"
    if os.getenv('OE_TEST_GAME_PANEL_GUIDES'):
        from test_game_panel_guides import exercise, local_build_script
        script += local_build_script()
    else:
        copy_from_external_source(tokens[0])
    script += 'window.__overexileVersion=' + json.dumps(package_version) + ';\n'
    script += '(() => {\nconst guideSources=' + Path('assets/guide-sources.json').read_text() + ';\n'
    script += Path('browser-import/device-library.js').read_text() + '\n'
    script += '\n'.join((Path('assets') / name).read_text() for name in
                        ('guide-tracking.js', 'character-tooltip.js', 'character-profile.js', 'character-comparison.js', 'mobalytics.js', 'bridge.js')) + '\n})();'
    script += '\nwindow.__privatePastes=[];document.addEventListener("paste",e=>{' \
              'if(e.target.matches(' + json.dumps(field) + '))window.__privatePastes.push({' \
              'trusted:e.isTrusted,fixture:' + json.dumps(tokens) + '.includes(e.clipboardData?.getData("text/plain"))});},true);'
    send('init', data_dir=str(root / 'profile'), url='https://app.solvedexile.com/poe2', script=script, planner_only=False)
    send('configure', x=0, y=0, width=2560, height=1440, target_id=game)
    send('show', visible=True)
    wait_until(lambda: loaded and layout is not None and latest.get('tree'), 'Actual planner did not load', 35)
    send('ready', ready=True)
    if os.getenv('OE_TEST_GAME_PANEL_GUIDES'):
        info = subprocess.check_output(['xwininfo','-id',hex(dock)],text=True)
        dock_y = int(re.search(r'Absolute upper-left Y:\s*(-?\d+)', info)[1]) + 20
        def check_panel_covered(label):
            def below_game():
                order = ids('_NET_CLIENT_LIST_STACKING')
                return order.index(dock) < order.index(game)
            wait_until(below_game, f'{label} raised the OS panel over PoE2', 2)
            wait_until(lambda: private_screenshot().getpixel((1900,dock_y)) != (32,16,64),
                       f'{label} exposed the OS panel', 2)
        def check_game_foreground(label):
            wait_until(lambda: ids('_NET_ACTIVE_WINDOW') == [game], f'{label} took keyboard focus from fullscreen PoE2', 2)
            check_panel_covered(label)
        def press_launcher(bounds):
            x,y,w,h = bounds
            move_pointer(round(x+w/2),round(y+h/2))
            time.sleep(.08)
            assert button(outer, 1, 1, 0)
            flush(outer)
            try:
                # Hold through KWin's asynchronous activation, before the
                # browser click changes the mode and releases any stolen focus.
                time.sleep(.4)
                assert not native_focus, 'Holding a guide launcher activated the browser'
                check_game_foreground('Holding a guide launcher')
            finally:
                assert button(outer, 1, 0, 0)
                flush(outer)
        def search_with_launchers():
            send('hotkey-enabled', enabled=True)
            wait_until(lambda: hotkey_registered, 'Ctrl+K was unavailable on the foreground passive tree')
            keys('Control_L','k')
            wait_until(lambda: native_focus and rect('[data-testid=desk-palette-input]'),
                       'Ctrl+K did not focus the real search palette')
            keys('x')
            wait_until(lambda: evaluate("document.activeElement?.value") == 'x', 'Search did not receive keyboard input')
            keys('Escape')
            wait_until(lambda: not rect('[data-testid=desk-palette-input]'), 'Search did not close')
            send('hotkey-enabled', enabled=False)
        def type_in_guide():
            wait_until(lambda: native_focus, 'The gem editor did not receive keyboard focus')
            check_panel_covered('Typing in the gem editor')
            keys('Control_L','a')
            keys('2')
        def scroll_at(px, py, steps):
            move_pointer(px, py)
            wheel = 5 if steps > 0 else 4
            for _ in range(abs(steps)):
                assert button(outer, wheel, 1, 0) and button(outer, wheel, 0, 0)
            flush(outer)
            time.sleep(.16)
        exercise(evaluate=evaluate, snapshot=lambda: latest, wait_until=wait_until, rect=rect, click=click,
                 move_pointer=move_pointer, click_game=click_game, screenshot=private_screenshot, root=root,
                 check_game_foreground=check_game_foreground, type_in_guide=type_in_guide, scroll_at=scroll_at,
                 press_launcher=press_launcher, search_with_launchers=search_with_launchers)
        raise SystemExit(0)
    if os.getenv('OE_TEST_GUIDE_UPDATES'):
        from test_guide_updates import exercise
        exercise(evaluate=evaluate, wait_until=wait_until, click=click, rect=rect, keys=keys,
                 copy=copy_from_external_source, requests=host_actions,
                 send=send, navigation_state=lambda: (navigation_count, bool(loaded and latest)),
                 screenshot=private_screenshot, root=root)
        raise SystemExit(0)
    welcome_game = '[data-testid="first-run-game-poe1"]'
    if rect(welcome_game):
        assert evaluate('document.querySelector("[data-overexile-mode-switch]")?.getAttribute("aria-checked")') == 'true'
        click(welcome_game)
        click('[data-testid="first-run-game-poe2"]')
        keys('Left')
        assert evaluate("""(() => {
          const one=document.querySelector('[data-testid="first-run-game-poe1"]');
          const two=document.querySelector('[data-testid="first-run-game-poe2"]');
          return one.disabled && one.getAttribute('aria-disabled')==='true' &&
            one.getAttribute('aria-checked')==='false' && two.getAttribute('aria-checked')==='true';
        })()"""), 'Welcome allowed selection of the unsupported PoE1 planner'
    if os.getenv('OE_TEST_MOBALYTICS_GUIDE'):
        mobalytics_import()
    elif os.getenv('OE_TEST_PLANNER_WINDOWS'):
        planner_windows()
    else:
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
    if auth_fixture:
        auth_fixture.shutdown()
        auth_fixture.server_close()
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
