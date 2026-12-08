#!/usr/bin/env bash
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/env.sh"
cd "$repository"
if [[ "$(uname -s)" == Linux && -n "${WAYLAND_DISPLAY:-}" && "${XDG_CURRENT_DESKTOP:-}" == *KDE* ]]; then
  # KDE's Qt layer-shell adapter is used on the current Ubuntu session.
  helper=target/kde-overlay/overexile-kde-host
  rebuild_helper=false
  if [[ ! -x "$helper" ]]; then
    rebuild_helper=true
  elif [[ -n "$(find native/kde-overlay -maxdepth 1 -type f \( -name '*.cpp' -o -name '*.h' -o -name '*.qml' -o -name '*.qrc' -o -name '*.js' -o -name CMakeLists.txt \) -newer "$helper" -print -quit)" ]]; then
    rebuild_helper=true
  fi
  if [[ " $* " != *" --planner-only "* && " $* " != *" --backend gtk "* && "$rebuild_helper" == true ]]; then
    if [[ ! -d "$repository/.deps/qt/sysroot/usr" ]] && command -v apt-get >/dev/null 2>&1 &&
       ! pkg-config --exists Qt6WebEngineQuick 2>/dev/null; then
      "$repository/scripts/build-kde-overlay.sh" --bootstrap-local
    else
      "$repository/scripts/build-kde-overlay.sh"
    fi
  fi
fi
exec cargo run --release -- "$@"
