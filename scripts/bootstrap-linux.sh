#!/usr/bin/env bash
# Install no system packages: obtain the official Ubuntu/Debian development
# packages in a project-local build sysroot. A standard system-wide dev setup
# can be used instead (see README).
set -euo pipefail
repository="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
root="$repository/.deps"
mkdir -p "$root/debs" "$root/sysroot" "$root/runtime"
mapfile -t packages < <(apt-get -s --no-install-recommends install libgtk-3-dev libwebkit2gtk-4.1-dev libgtk-layer-shell-dev 2>/dev/null | awk '/^Inst /{print $2}' | sort -u)
if (("${#packages[@]}" > 0)); then
  (cd "$root/debs"; apt-get download "${packages[@]}")
  for deb in "$root"/debs/*.deb; do dpkg-deb -x "$deb" "$root/sysroot"; done
fi
triplet="$(gcc -dumpmachine)"
lib="$root/sysroot/usr/lib/$triplet"
if [[ -d "$lib" ]]; then
  while IFS= read -r -d '' link; do
    dest="$(readlink "$link")"
    if [[ -e "/usr/lib/$triplet/$dest" ]]; then ln -sfn "/usr/lib/$triplet/$dest" "$link"; fi
  done < <(find "$lib" -maxdepth 1 -xtype l -type l -print0)
  if [[ -e "$lib/libgtk-layer-shell.so.0" ]]; then
    ln -sfn "$lib/libgtk-layer-shell.so.0" "$root/runtime/libgtk-layer-shell.so.0"
  fi
fi
echo "Local build dependencies ready. Use scripts/run.sh."
