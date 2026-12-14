#!/usr/bin/env bash
# Use an isolated browser profile, X server and D-Bus session, never the game.
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/env.sh"
cd "$repository"
python="${OVEREXILE_TEST_PYTHON:-/usr/bin/python3}"
tmp="$(mktemp -d /tmp/overexile-tray-controller.XXXXXX)"
trap 'rm -rf "$tmp"' EXIT
mkdir -m700 "$tmp"/{home,runtime,config,cache,data}
executable="$repository/target/release/overexile"
fixture_args=()
if [[ $# -eq 2 && "$1" == "--flatpak" ]]; then
    # Install the downloaded bundle in a disposable user installation. Its
    # runtime can be shared from the system installation, as on the release runner.
    export FLATPAK_USER_DIR="$tmp/flatpak"
    flatpak install --user --noninteractive --bundle --no-deps --no-related "$2"
    executable=io.github.badhex.OverExile
    fixture_args+=(--flatpak)
elif [[ $# -eq 1 || ( $# -eq 2 && "${2:-}" == "--qt" ) ]]; then
    # Optional integration check against a freshly packaged Linux archive.
    # The whole installation and acknowledgment workspace are disposable.
    executable="$("$python" - "$1" "$tmp" <<'PY'
import sys, tarfile
from pathlib import Path
root = Path(sys.argv[2]) / "install"
root.mkdir()
with tarfile.open(sys.argv[1], "r:gz") as archive:
    archive.extractall(root, filter="data")
executables = list(root.glob("overexile-v*-linux-x86_64/overexile"))
assert len(executables) == 1
print(executables[0].resolve())
PY
)"
    fixture_args+=(--managed)
    if [[ $# -eq 2 ]]; then fixture_args+=(--qt); fi
elif [[ $# -ne 0 ]]; then
    echo "Usage: $0 [fresh-linux-release.tar.gz [--qt] | --flatpak bundle.flatpak]" >&2
    exit 2
fi
export OE_TRAY_CONTROLLER_TMP="$tmp" HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/runtime"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_DATA_HOME="$tmp/data"
export GDK_BACKEND=x11 XDG_SESSION_TYPE=x11
export QT_QPA_PLATFORM=xcb
unset WAYLAND_DISPLAY WAYLAND_SOCKET DISPLAY XAUTHORITY SESSION_MANAGER
if ! timeout 65s xvfb-run -a -s '-screen 0 1920x1080x24' dbus-run-session -- \
    "$python" tests/fixtures/tray_controller_session.py "$executable" "${fixture_args[@]}"; then
    tail -n 35 "$tmp/app.log" 2>/dev/null || true
    exit 1
fi
if [[ $# -eq 1 && -f "${1%.tar.gz}.flatpak" ]]; then
    bash scripts/test-tray-controller.sh --flatpak "${1%.tar.gz}.flatpak"
fi
