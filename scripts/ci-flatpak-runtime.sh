#!/usr/bin/env bash
# Cache only the GNOME runtime. Flathub remains the trust root on a cache hit.
set -euo pipefail
ref=runtime/org.gnome.Platform/x86_64/51
system_repo=/var/lib/flatpak/repo
cache_dir="$RUNNER_TEMP/overexile-gnome-runtime"
case "$1" in
    resolve)
        sudo flatpak remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
        commit=$(flatpak remote-info --system --show-commit flathub "$ref")
        [[ "$commit" =~ ^[0-9a-f]{64}$ ]]
        echo "commit=$commit" >> "$GITHUB_OUTPUT"
        ;;
    install)
        if [[ -f "$cache_dir/config" ]] &&
            [[ "$(ostree --repo="$cache_dir" rev-parse "$ref")" == "$2" ]] &&
            sudo ostree --repo="$system_repo" pull-local --untrusted --gpg-verify --remote=flathub "$cache_dir" "$ref"; then
            sudo flatpak install --system --noninteractive --no-related --no-pull flathub "$ref"
        else
            sudo flatpak install --system --noninteractive --no-related flathub "$ref"
            installed=$(flatpak info --system --show-commit "$ref")
            # A Flathub deployment can change between resolving the key and installation.
            if [[ "$installed" == "$2" && ! -e "$cache_dir/config" ]]; then
                ostree --repo="$cache_dir" init --mode=archive
                ostree --repo="$cache_dir" pull-local "$system_repo" "$installed"
                ostree --repo="$cache_dir" refs --create="$ref" "$installed"
            fi
        fi
        ;;
    *) exit 2 ;;
esac
