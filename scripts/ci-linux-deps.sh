#!/usr/bin/env bash
# GitHub-hosted Ubuntu 26.04 runner setup. Local users can use bootstrap-linux.sh.
set -euo pipefail
if [[ "${GITHUB_ACTIONS:-}" != true ]]; then
  echo 'This script installs development packages only on a GitHub Actions runner.' >&2
  exit 1
fi
if [[ $# -gt 1 || ( $# -eq 1 && $1 != --flatpak ) ]]; then
  echo "Usage: $0 [--flatpak]" >&2
  exit 2
fi
packages=(
  build-essential cmake pkg-config
  libgtk-3-dev libwebkit2gtk-4.1-dev
  qt6-base-dev qt6-declarative-dev qt6-webengine-dev qt6-webengine-dev-tools
  qt6-webchannel-dev qt6-positioning-dev liblayershellqtinterface-dev
  libkf6globalaccel-dev layer-shell-qt qt6-wayland qt6-qpa-plugins
  qml6-module-qtquick qml6-module-qtquick-window qml6-module-qtqml-workerscript
  qml6-module-qtquick-controls qml6-module-qtquick-dialogs qml6-module-qtquick-templates
  qml6-module-qtwebengine qml6-module-qtwebchannel
  xvfb xauth dbus-x11 python3-dbus python3-gi x11-utils
)
if [[ ${1:-} == --flatpak ]]; then
  packages+=(flatpak ostree gnupg xdg-desktop-portal appstream-compose desktop-file-utils python3-xlib)
fi
if [[ -n ${OE_APT_PLAN:-} ]]; then
  sudo apt-get update
  python3 scripts/ci-apt.py plan "$OE_APT_PLAN" "${packages[@]}" >> "$GITHUB_OUTPUT"
  exit
fi
archive_args=()
if [[ -z ${OE_APT_CACHE:-} ]]; then
  sudo apt-get update
elif python3 scripts/ci-apt.py fetch "$RUNNER_TEMP/overexile-apt.json" "$OE_APT_CACHE"; then
  archive_args=(--no-download -o "Dir::Cache::archives=$OE_APT_CACHE")
else
  echo "Verified package cache unavailable. Using the runner's normal APT downloads." >&2
fi
sudo apt-get install -y --no-install-recommends "${archive_args[@]}" "${packages[@]}"
if [[ ${#archive_args[@]} -gt 0 && -n ${GITHUB_OUTPUT:-} ]] && compgen -G "$OE_APT_CACHE/*.deb" >/dev/null; then
  echo 'cacheable=true' >> "$GITHUB_OUTPUT"
fi
