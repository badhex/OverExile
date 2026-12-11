#!/usr/bin/env bash
# Optional integration test using kwin_wayland and kscreen-doctor.
# It never connects to the user's Wayland display.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
tmp="$(mktemp -d /tmp/overexile-kwin-test.XXXXXX)"
trap 'rm -rf "$tmp"' EXIT
mkdir -m700 "$tmp"/runtime "$tmp"/config "$tmp"/cache "$tmp"/data
export OE_TMP="$tmp" XDG_RUNTIME_DIR="$tmp/runtime"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export WAYLAND_DISPLAY=overexile-test QT_QPA_PLATFORM=wayland QT_QPA_PLATFORMTHEME=none QT_STYLE_OVERRIDE=Fusion
unset DISPLAY WAYLAND_SOCKET XAUTHORITY SESSION_MANAGER
ulimit -c 0
if ! timeout 30s dbus-run-session -- bash -euo pipefail -c '
kwin_wayland --virtual --width 1000 --height 700 --output-count 2 --socket overexile-test \
    --no-lockscreen --no-global-shortcuts --no-kactivities >"$OE_TMP/kwin.log" 2>&1 &
kwin=$!
trap "kill $kwin 2>/dev/null || true; wait $kwin 2>/dev/null || true" EXIT
for i in $(seq 1 100); do
    [[ -S "$XDG_RUNTIME_DIR/overexile-test" ]] && break
    sleep .05
done
[[ -S "$XDG_RUNTIME_DIR/overexile-test" ]] || exit 2
python3 native/kde-overlay/test_wayland_session.py
' >"$tmp/session.log" 2>&1; then
    grep -E '^status|^geometry|^website|^loaded|^closed|^Traceback|^AssertionError|^Virtual' "$tmp/session.log" | tail -n30 || true
    tail -n30 "$tmp/host.log" 2>/dev/null || true
    exit 1
fi
grep -E '^status|^geometry|^website|^loaded|^closed|^Virtual' "$tmp/session.log" || true
grep -E 'get_layer_surface|set_input_region|ack_configure|wl_region#[0-9]+.add|set_multiplier' "$tmp/host.log" | tail -n30
