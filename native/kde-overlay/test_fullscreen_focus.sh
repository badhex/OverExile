#!/usr/bin/env bash
# A wholly private KWin/XWayland session with synthetic fullscreen/dock
# windows. Never uses the user's display, browser profile, or input devices.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
tmp="$(mktemp -d /tmp/overexile-fullscreen-focus.XXXXXX)"
mkdir -m700 "$tmp"/{runtime,config,cache,data,home}
export OE_TMP="$tmp" OE_FOCUS_TEST_ROOT="$root" HOME="$tmp/home"
export XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
export XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export WAYLAND_DISPLAY=overexile-fullscreen-focus QT_QPA_PLATFORM=wayland QT_QPA_PLATFORMTHEME=none QT_STYLE_OVERRIDE=Fusion
unset DISPLAY XAUTHORITY SESSION_MANAGER
ulimit -c 0

# KWin starts this process with its new private XWayland DISPLAY. Starting the
# fixture outside this child session would risk using an existing X server.
cat > "$tmp/session" <<'EOF'
#!/usr/bin/env bash
python3 "$OE_FOCUS_TEST_ROOT/native/kde-overlay/test_fullscreen_focus.py" >"$OE_TMP/test.log" 2>&1
result=$?
printf '%s\n' "$result" >"$OE_TMP/result"
exit "$result"
EOF
chmod 700 "$tmp/session"
result=0
timeout 75s dbus-run-session -- kwin_wayland --virtual --width 900 --height 600 \
    --socket "$WAYLAND_DISPLAY" --no-lockscreen --no-kactivities --xwayland \
    --exit-with-session "$tmp/session" >"$tmp/kwin.log" 2>&1 || result=$?
if [[ ! -f "$tmp/result" ]]; then
    result=1
elif [[ "$result" == 0 ]]; then
    result="$(cat "$tmp/result")"
fi
cat "$tmp/test.log" 2>/dev/null || true
if [[ "$result" != 0 ]]; then
    tail -n 35 "$tmp/host.log" 2>/dev/null || true
    tail -n 35 "$tmp/kwin.log" 2>/dev/null || true
fi
python3 - "$tmp" <<'PY_CLEAN'
from pathlib import Path
import shutil,sys
root=Path(sys.argv[1]); assert root.name.startswith('overexile-fullscreen-focus.')
for name in ('profile','cache','config','data','runtime','home'):
    p=root/name
    if p.is_dir() and not p.is_symlink(): shutil.rmtree(p)
PY_CLEAN
echo "Private fullscreen focus test logs: $tmp"
exit "$result"
