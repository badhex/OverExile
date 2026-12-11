#!/usr/bin/env bash
# Real keyboard/clipboard regression on a nested KWin inside disposable Xvfb.
# Never connect to the user's display or clipboard.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
tmp="$(mktemp -d /tmp/overexile-clipboard-focus.XXXXXX)"
mkdir -m700 "$tmp"/{runtime,config,cache,data,home}
export OE_TMP="$tmp" OE_TEST_ROOT="$root" HOME="$tmp/home"
export XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
export XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export WAYLAND_DISPLAY=overexile-clipboard-focus QT_QPA_PLATFORM=wayland
export QT_QPA_PLATFORMTHEME=none QT_STYLE_OVERRIDE=Fusion
duration=100s
if [[ "${1:-}" == "--planner-windows" ]]; then
    export OE_TEST_PLANNER_WINDOWS=1
    duration=240s
elif [[ "${1:-}" == "--mobalytics-guide" ]]; then
    export OE_TEST_MOBALYTICS_GUIDE=1
elif [[ "${1:-}" == "--full-guide-import" ]]; then
    export OE_TEST_MOBALYTICS_GUIDE=full
elif [[ "${1:-}" == "--guide-updates" ]]; then
    export OE_TEST_GUIDE_UPDATES=1
    duration=240s
elif [[ "${1:-}" == "--game-panel-guides" ]]; then
    export OE_TEST_GAME_PANEL_GUIDES=1
    duration=120s
elif [[ "${1:-}" == "--authentication-return" ]]; then
    export OE_TEST_AUTH_RETURN=1
elif [[ $# -ne 0 ]]; then
    echo "Usage: $0 [--planner-windows|--mobalytics-guide|--full-guide-import|--guide-updates|--game-panel-guides|--authentication-return]" >&2
    exit 2
fi
unset DISPLAY XAUTHORITY WAYLAND_SOCKET SESSION_MANAGER
ulimit -c 0
cat > "$tmp/session" <<'EOF'
#!/usr/bin/env bash
python3 "$OE_TEST_ROOT/native/kde-overlay/test_clipboard_focus.py" >"$OE_TMP/test.log" 2>&1
result=$?
printf '%s\n' "$result" >"$OE_TMP/result"
exit "$result"
EOF
chmod 700 "$tmp/session"
result=0
timeout "$duration" dbus-run-session -- xvfb-run -a -s '-screen 0 2560x1440x24' bash -euo pipefail -c '
export OE_OUTER_DISPLAY="$DISPLAY" OE_OUTER_AUTH="$XAUTHORITY"
# Use the X11 backend, not --virtual: real input on the private outer
# Xvfb window reaches the actual nested Wayland seat.
kwin_wayland --x11-display "$DISPLAY" --width 2560 --height 1440 \
    --socket "$WAYLAND_DISPLAY" --no-lockscreen --no-kactivities --xwayland \
    --exit-with-session "$OE_TMP/session"
' >"$tmp/kwin.log" 2>&1 || result=$?
if [[ ! -f "$tmp/result" ]]; then
    result=1
elif [[ "$result" == 0 ]]; then
    result="$(cat "$tmp/result")"
fi
cat "$tmp/test.log" 2>/dev/null || true
if [[ "$result" != 0 ]]; then tail -n 25 "$tmp/kwin.log" || true; fi
python3 - "$tmp" <<'PY'
from pathlib import Path
import shutil,sys
root=Path(sys.argv[1]); assert root.name.startswith('overexile-clipboard-focus.')
for name in ('profile','cache','config','data','runtime','home'):
    p=root/name
    if p.is_dir() and not p.is_symlink():shutil.rmtree(p)
PY
echo "Private clipboard focus logs: $tmp"
exit "$result"
