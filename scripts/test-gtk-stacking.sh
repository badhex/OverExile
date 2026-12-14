#!/usr/bin/env bash
# Keep the game, window manager, profile and both display servers disposable.
set -euo pipefail
cd "$(dirname -- "${BASH_SOURCE[0]}")/.."
if [[ $# -eq 0 ]]; then
    bash scripts/test-gtk-stacking.sh x11
    exec bash scripts/test-gtk-stacking.sh xwayland
fi
if [[ $# -ne 1 || ( "$1" != x11 && "$1" != xwayland ) ]]; then
    echo "Usage: $0 [x11|xwayland]" >&2
    exit 2
fi
tmp="$(mktemp -d /tmp/overexile-gtk-stacking.XXXXXX)"
trap 'rm -rf "$tmp"' EXIT
mkdir -m700 "$tmp"/{home,runtime,config,cache,data}
export OE_GTK_TEST_DIR="$tmp" HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/runtime"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export XDG_CURRENT_DESKTOP=KDE
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY WAYLAND_SOCKET SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS
if [[ "$1" == x11 ]]; then
    export GDK_BACKEND=x11 QT_QPA_PLATFORM=xcb XDG_SESSION_TYPE=x11
    command=(bash -euc '
        kwin_x11 --replace >"$OE_GTK_TEST_DIR/kwin.log" 2>&1 &
        kwin=$!
        trap "kill $kwin 2>/dev/null || true" EXIT
        for i in {1..80}; do
            if xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id"; then break; fi
            sleep .05
        done
        /usr/bin/python3 tests/fixtures/gtk_stacking.py')
else
    export WAYLAND_DISPLAY=overexile-gtk-stacking QT_QPA_PLATFORM=wayland XDG_SESSION_TYPE=wayland
    unset GDK_BACKEND
    # A windowed compositor gives the nested Wayland seat real input events
    # from our private Xvfb server, including releases observed by XWayland.
    command=(bash -euc '
        export OE_GTK_OUTER_DISPLAY="$DISPLAY" OE_GTK_OUTER_AUTH="$XAUTHORITY"
        exec kwin_wayland --x11-display "$DISPLAY" --width 1280 --height 800 --socket "$WAYLAND_DISPLAY" \
            --no-lockscreen --no-kactivities --xwayland --exit-with-session "/usr/bin/python3 tests/fixtures/gtk_stacking.py"')
fi
if ! timeout 65s xvfb-run -a -s '-screen 0 1280x800x24' dbus-run-session -- "${command[@]}" >"$tmp/test.log" 2>&1 || [[ ! -f "$tmp/passed" ]]; then
    tail -n 25 "$tmp/test.log"
    tail -n 20 "$tmp/host.log" 2>/dev/null || true
    exit 1
fi
echo "GTK $1 game ownership, foreground stacking, target replacement and removal passed."
