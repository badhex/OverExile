#!/usr/bin/env bash
# Build the independent Qt6/LayerShellQt presentation helper.
# A system SDK works, or --bootstrap-local can use the installed Debian/Ubuntu
# Qt runtime and matching development packages without installing anything.
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
local_sdk="$root/.deps/qt"
build="${OVEREXILE_KDE_BUILD_DIR:-$root/target/kde-overlay}"
if [[ "${1:-}" == --bootstrap-local ]]; then
    shift
    mkdir -p "$local_sdk/debs" "$local_sdk/sysroot"
    (
        cd "$local_sdk/debs"
        apt-get download qt6-webengine-dev qt6-webengine-dev-tools qt6-webchannel-dev \
            qt6-positioning-dev qt6-declarative-dev qt6-declarative-dev-tools \
            liblayershellqtinterface-dev libkf6globalaccel-dev
        for deb in *.deb; do dpkg-deb -x "$deb" ../sysroot; done
    )
fi
args=()
if [[ -d "$local_sdk/sysroot/usr" ]]; then
    triplet="$(gcc -dumpmachine)"
    lib="$local_sdk/sysroot/usr/lib/$triplet"
    # The official dev packages contain relative linker symlinks. Resolve
    # them against the matching system runtime; never install or copy it.
    for link in "$lib"/*.so; do
        [[ -L "$link" ]] || continue
        dest="$(readlink "$link")"
        runtime="/usr/lib/$triplet/$dest"
        [[ -e "$runtime" ]] || continue
        real="$(readlink -f "$runtime")"
        [[ -e "$lib/$dest" ]] || ln -sfn "$runtime" "$lib/$dest"
        [[ -e "$lib/${real##*/}" ]] || ln -sfn "$real" "$lib/${real##*/}"
    done
    args+=("-DQT_DISABLE_NO_DEFAULT_PATH_IN_QT_PACKAGES=ON"
           "-DCMAKE_PREFIX_PATH=$local_sdk/sysroot/usr${CMAKE_PREFIX_PATH:+;${CMAKE_PREFIX_PATH}}")
fi
cmake -S "$root/native/kde-overlay" -B "$build" -DCMAKE_BUILD_TYPE=Release "${args[@]}" "$@"
cmake --build "$build" --parallel
printf 'KDE host: %s/overexile-kde-host\n' "$build"
