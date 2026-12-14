"""Local HTTPS pages that exercise Chromium's real beforeunload and OAuth return."""
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import ssl
import subprocess
import threading
from urllib.parse import urlsplit


SITE = "app.solvedexile.com"
PROVIDER = "xsvkijktgptxcqkndetf.supabase.co"
START = f"https://{PROVIDER}/auth/v1/authorize?provider=discord&redirect_to=https%3A%2F%2F{SITE}%2Fpoe2"
PAGE = """<!doctype html><style>
body { background: white; } a, button { display:block; width:200px; height:42px; margin:8px; }
</style>"""
PLANNER = PAGE + f"""
<button id="edit">Edit planner</button><a id="signin" href="{START}" target="_blank">Link Discord</a>
<script>
window.documentId=crypto.randomUUID();
document.querySelector('#edit').onclick=e=>{{
  if(!e.isTrusted)return;
  window.edits=(window.edits||0)+1;
  window.onbeforeunload=e=>{{e.preventDefault();e.returnValue='';}};
}};
</script>"""
AUTHORIZE = PAGE + f"""
<a href="https://{SITE}/auth/fixture">Finish with Return button</a>
<a href="https://{SITE}/poe2">Finish with automatic return</a>"""
CALLBACK = PAGE + """
<button onclick="if(event.isTrusted) window.onbeforeunload=e=>{e.preventDefault();e.returnValue=''}">
Arm provider's own leave prompt</button>"""


def local_provider(tmp):
    """Redirect only the disposable browser's two HTTPS origins to localhost."""
    cert, key = tmp / "fixture.crt", tmp / "fixture.key"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                    "-subj", f"/CN={SITE}", "-addext", f"subjectAltName=DNS:{SITE},DNS:{PROVIDER}",
                    "-keyout", key, "-out", cert], check=True, capture_output=True)
    pub = subprocess.check_output(["openssl", "x509", "-in", cert, "-pubkey", "-noout"])
    der = subprocess.check_output(["openssl", "pkey", "-pubin", "-outform", "DER"], input=pub)
    pin = base64.b64encode(hashlib.sha256(der).digest()).decode()

    class Fixture(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            path = urlsplit(self.path).path
            html = {"/poe2": PLANNER, "/auth/fixture": CALLBACK, "/auth/v1/authorize": AUTHORIZE}.get(path)
            data = (html or "").encode()
            self.send_response(200 if html else 404)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    cert.unlink()
    key.unlink()
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = server.server_address[1]
    rules = f'MAP {SITE} 127.0.0.1:{port},MAP {PROVIDER} 127.0.0.1:{port},MAP * ~NOTFOUND'
    flags = os.getenv("QTWEBENGINE_CHROMIUM_FLAGS", "")
    return server, dict(os.environ, QTWEBENGINE_CHROMIUM_FLAGS=(
        f'{flags} --no-proxy-server --host-resolver-rules="{rules}" --ignore-certificate-errors-spki-list={pin}'))


def exercise(evaluate, wait_for, window, click, show_main, send, reload_accepted):
    """window(title) returns the visible client's x, y, width and height."""
    planner = '"OverExile"'
    provider = f"OverExile sign-in — https://{PROVIDER}"
    returned = f"OverExile sign-in — https://{SITE}"
    question = "Leave the planner?"
    catalog = Path(__file__).resolve().parents[2] / "assets/overlay-locales.json"
    french = json.loads(catalog.read_text())["fr"]

    def request_reload(token=""):
        send("request-reload", update_token=token)

    def press(title, x, y):
        left, top, width, height = wait_for(lambda: window(title), f"No visible {title} window")
        click(left + (x if x >= 0 else width + x), top + (y if y >= 0 else height + y))

    def sign_in():
        press(planner, 80, 81)
        wait_for(lambda: window(provider), "Could not reopen the disposable provider")

    def assert_draft(count):
        assert evaluate("window.documentId") == original, "The original planner was replaced"
        assert evaluate("window.edits") == count, "The in-memory planner draft was lost"

    original = evaluate("window.documentId")
    assert original, "Local planner did not load"
    press(planner, 80, 26)
    wait_for(lambda: evaluate("window.edits") == 1, "Trusted edit did not reach the planner")
    sign_in()
    send("language", messages=french)
    localized_provider = french["OverExile sign-in — {origin}"].replace("{origin}", f"https://{PROVIDER}")
    assert localized_provider != provider
    press(localized_provider, -85, 34)
    wait_for(lambda: not window(localized_provider), "Cancel kept the provider open")
    send("language", messages={})
    assert_draft(1)
    press(planner, 80, 26)
    wait_for(lambda: evaluate("window.edits") == 2, "Cancel did not restore real planner input")
    print("PASS Cancel keeps the unsaved document and restores native input", flush=True)

    sign_in()
    press(provider, 85, 94)
    wait_for(lambda: window(returned), "Manual callback did not load")
    press(returned, 80, 94)  # install a separate beforeunload handler in the finished provider
    press(returned, -85, 34)
    press(question, -148, -29)  # Stay
    wait_for(lambda: not window(question), "Stay did not dismiss the planner confirmation")
    assert_draft(2)
    press(planner, 80, 26)
    wait_for(lambda: evaluate("window.edits") == 3, "Stay left the planner unclickable")
    print("PASS Return closes a guarded provider, and Stay keeps the original draft editable", flush=True)

    sign_in()
    press(provider, 80, 145)
    press(question, -58, -29)  # Leave
    wait_for(lambda: evaluate("window.documentId") not in (original, None),
             "Leave did not complete the requested reload")
    assert evaluate("window.edits || 0") == 0
    show_main()
    press(planner, 80, 26)
    wait_for(lambda: evaluate("window.edits") == 1, "The refreshed planner received no native input")
    print("PASS automatic completion waits for Leave and restores the refreshed planner", flush=True)

    document = evaluate("window.documentId")
    request_reload("a" * 64)
    wait_for(lambda: window(question), "The planner did not ask before reloading")
    send("language", messages=french)
    localized_question = french[question]
    assert localized_question != question
    press(localized_question, -148, -29)
    wait_for(lambda: not window(localized_question), "Stay left the reload confirmation open")
    assert not reload_accepted() and evaluate("window.documentId") == document
    assert evaluate("window.edits") == 1
    send("language", messages={})
    request_reload()
    press(question, -58, -29)
    wait_for(lambda: reload_accepted() == [""], "Plain reload reused the canceled update")
    request_reload("b" * 64)
    press(question, -58, -29)
    wait_for(lambda: reload_accepted() == ["", "b" * 64], "Leave did not return the current update offer")
    print("PASS Stay preserves the draft, and Leave authorizes only the requested reload or update", flush=True)


def kwin_windows(root, host_pid):
    """Observe client geometry only on the private KWin instance that the harness verified."""
    marker = "OE-PRIVATE-AUTH-WINDOWS "
    observer = root / "auth-window-positions.js"
    observer.write_text("""
function report() {
    const windows = workspace.windowList().filter(w => w.pid === PID && !w.deleted && !w.hidden);
    console.warn(MARKER + JSON.stringify(windows.map(w => [w.caption, w.clientGeometry])));
}
function watch(w) {
    if (w.pid !== PID) return;
    w.captionChanged.connect(report);
    w.clientGeometryChanged.connect(report);
    report();
}
workspace.windowList().forEach(watch);
workspace.windowAdded.connect(watch);
workspace.windowRemoved.connect(report);
report();
""".replace("PID", str(host_pid)).replace("MARKER", json.dumps(marker)))
    def call(method, *args):
        return subprocess.check_output(["gdbus", "call", "--session", "--dest", "org.kde.KWin",
            "--object-path", "/Scripting", "--method", f"org.kde.kwin.Scripting.{method}", *args], text=True)
    call("loadScript", str(observer), "overexile-private-auth")
    call("start")

    def geometry(title):
        if title == '"OverExile"':
            return (0, 0, 2560, 1440)
        for line in reversed((root / "kwin.log").read_text().splitlines()):
            if marker in line:
                for caption, rect in json.loads(line.split(marker, 1)[1]):
                    if title in caption and rect["width"] and rect["height"]:
                        return [rect[k] for k in ("x", "y", "width", "height")]
                break
    return geometry
