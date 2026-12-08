#!/usr/bin/env bash
# Pixel-level WebEngine regression test in a separate virtual KWin compositor.
# No connection to the user's desktop. Retain the synthetic screenshot evidence.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
tmp="$(mktemp -d /tmp/overexile-alpha-test.XXXXXX)"
mkdir -m700 "$tmp"/runtime "$tmp"/config "$tmp"/cache "$tmp"/data
export OE_TMP="$tmp" XDG_RUNTIME_DIR="$tmp/runtime"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export WAYLAND_DISPLAY=overexile-alpha-test QT_QPA_PLATFORM=wayland QT_QPA_PLATFORMTHEME=none QT_STYLE_OVERRIDE=Fusion
if [[ "${1:-}" == "--real-site" ]]; then
    export OE_TEST_WIDTH=2560 OE_TEST_HEIGHT=1440 OE_TEST_SCALE=1 OE_TEST_SCRIPT=test_site_modes.py
elif [[ "${1:-}" == "--items-tree" ]]; then
    export OE_TEST_WIDTH=2560 OE_TEST_HEIGHT=1440 OE_TEST_SCALE=1 OE_TEST_SCRIPT=test_items_tree.py
elif [[ "${1:-}" == "--projection-transport" ]]; then
    export OE_TEST_WIDTH=2560 OE_TEST_HEIGHT=1440 OE_TEST_SCALE=1 OE_TEST_SCRIPT=test_projection_transport.py
elif [[ "${1:-}" == "--pixel-quality" ]]; then
    export OE_TEST_SCALE="${2:-1}" OE_TEST_SCRIPT=test_browser_pixels.py
    export OE_TEST_WIDTH=1600 OE_TEST_HEIGHT=1000
else
    export OE_TEST_WIDTH=900 OE_TEST_HEIGHT=600 OE_TEST_SCALE=1 OE_TEST_SCRIPT=test_browser_alpha.py
fi
unset DISPLAY SESSION_MANAGER
ulimit -c 0
result=0
timeout 80s dbus-run-session -- bash -euo pipefail -c '
kwin_wayland --virtual --width "$OE_TEST_WIDTH" --height "$OE_TEST_HEIGHT" --scale 1 --output-count 1 --socket overexile-alpha-test \
    --no-lockscreen --no-global-shortcuts --no-kactivities >"$OE_TMP/kwin.log" 2>&1 &
kwin=$!
trap "kill $kwin 2>/dev/null || true; wait $kwin 2>/dev/null || true" EXIT
for i in $(seq 1 100); do
    [[ -S "$XDG_RUNTIME_DIR/overexile-alpha-test" ]] && break
    sleep .05
done
[[ -S "$XDG_RUNTIME_DIR/overexile-alpha-test" ]]
python3 "native/kde-overlay/$OE_TEST_SCRIPT"
' >"$tmp/session.log" 2>&1 || result=$?
grep -E '^ALPHA|^SITE|^PIXEL|^TRANSPORT|^Traceback|^AssertionError' "$tmp/session.log" || true
# Preserve only the visual evidence and traces, not a disposable browser profile.
python3 - "$tmp" <<'PY_CLEAN'
import shutil
import sys
from pathlib import Path
root = Path(sys.argv[1])
assert root.name.startswith("overexile-alpha-test.")
for name in ("profile", "quick-profile", "direct-profile", "cache", "config", "data", "runtime"):
    child = root / name
    if child.is_dir() and not child.is_symlink():
        shutil.rmtree(child)
PY_CLEAN
echo "Synthetic alpha screenshots and logs: $tmp"
exit "$result"
