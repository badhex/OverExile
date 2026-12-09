#!/usr/bin/env bash
# Test KGlobalAccel on an isolated D-Bus session and virtual KWin output.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
tmp="$(mktemp -d /tmp/overexile-hotkey-test.XXXXXX)"
mkdir -m700 "$tmp"/{runtime,config,cache,data}
export OE_TMP="$tmp" XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
export XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export WAYLAND_DISPLAY=overexile-hotkey-test QT_QPA_PLATFORM=wayland QT_QPA_PLATFORMTHEME=none QT_STYLE_OVERRIDE=Fusion
unset DISPLAY SESSION_MANAGER
if [[ "${OVEREXILE_TEST_REAL_SEARCH:-}" == 1 ]]; then
  export OE_HOTKEY_WIDTH=2560 OE_HOTKEY_HEIGHT=1440
else
  export OE_HOTKEY_WIDTH=900 OE_HOTKEY_HEIGHT=600
fi
# Give the shortcut the same exact XWayland target as the real controller.
# KWin passes its private display and Xauthority only to this session.
cat > "$tmp/session" <<'EOF'
#!/usr/bin/env bash
python3 native/kde-overlay/test_hotkey.py
echo "$?" > "$OE_TMP/result"
EOF
chmod 700 "$tmp/session"
result=0
timeout 100s dbus-run-session -- kwin_wayland --virtual --width "$OE_HOTKEY_WIDTH" --height "$OE_HOTKEY_HEIGHT" \
  --socket "$WAYLAND_DISPLAY" --no-lockscreen --no-kactivities --xwayland \
  --exit-with-session "$tmp/session" >"$tmp/session.log" 2>&1 || result=$?
if [[ ! -f "$tmp/result" ]]; then result=1; elif [[ "$result" == 0 ]]; then result="$(cat "$tmp/result")"; fi
grep -E '^HOTKEY|^Traceback|^AssertionError' "$tmp/session.log" || true
python3 - "$tmp" <<'PY_CLEAN'
from pathlib import Path
import shutil,sys
root=Path(sys.argv[1]);assert root.name.startswith('overexile-hotkey-test.')
for name in ('profile','cache','config','data','runtime'):
 p=root/name
 if p.is_dir() and not p.is_symlink():shutil.rmtree(p)
PY_CLEAN
echo "Private hotkey test logs: $tmp"
exit "$result"
