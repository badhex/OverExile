#!/usr/bin/env bash
# Source this script (or use run.sh) on Linux. Nothing is written outside
# the project's ignored build dependency/cache directories.
repository="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
if ! command -v cargo >/dev/null 2>&1; then
  for toolchain in "$HOME"/.rustup/toolchains/*/bin; do
    if [[ -x "$toolchain/cargo" && -x "$toolchain/rustc" ]]; then
      export PATH="$toolchain:$PATH"
      break
    fi
  done
fi
if [[ "$(uname -s)" == Linux ]] && command -v gcc >/dev/null 2>&1; then
  triplet="$(gcc -dumpmachine)"
  if [[ -d "$repository/.deps/sysroot/usr/lib/$triplet/pkgconfig" ]]; then
  root="$repository/.deps/sysroot"
  export PKG_CONFIG_PATH="$root/usr/lib/$triplet/pkgconfig:$root/usr/share/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  export PKG_CONFIG_SYSROOT_DIR="$root"
  export LD_LIBRARY_PATH="$repository/.deps/runtime${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  fi
fi
