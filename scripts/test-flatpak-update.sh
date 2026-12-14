#!/usr/bin/env bash
# Exercise migration and the real UpdateMonitor/Spawn APIs in a private installation.
set -euo pipefail
bundle=$(realpath "$1")
probe=$(realpath "$2")
version=${3#v}
app=io.github.badhex.OverExile
work=$(mktemp -d)
server_pid=
cleanup() {
    if [[ -n "$server_pid" ]]; then kill "$server_pid" 2>/dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT
mkdir -m700 "$work"/{home,runtime,config,cache,data,keys}
export HOME="$work/home" XDG_RUNTIME_DIR="$work/runtime" XDG_CONFIG_HOME="$work/config"
export XDG_CACHE_HOME="$work/cache" XDG_DATA_HOME="$work/data" FLATPAK_USER_DIR="$work/installation"
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS
# Use a different key for every test. Release signing credentials are never needed.
gpg --batch --homedir "$work/keys" --pinentry-mode loopback --passphrase '' \
    --quick-generate-key 'OverExile update fixture' ed25519 sign 0
fingerprint=$(gpg --homedir "$work/keys" --with-colons --list-secret-keys | awk -F: '$1=="fpr" {print $10; exit}')
# Serve only public OSTree objects, using the same HTTP transport as GitHub Pages.
python3 - "$work/channel" "$work/port" <<'PY' &
import functools, http.server, pathlib, sys
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1])
with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
    pathlib.Path(sys.argv[2]).write_text(str(server.server_port))
    server.serve_forever()
PY
server_pid=$!
for _ in {1..100}; do [[ -s "$work/port" ]] && break; sleep .05; done
url="http://127.0.0.1:$(cat "$work/port")"
sign() {
    FLATPAK_SIGNING_FINGERPRINT="$fingerprint" \
    FLATPAK_SIGNING_KEY="$(gpg --homedir "$work/keys" --armor --export-secret-keys "$fingerprint")" \
        python3 scripts/sign-flatpak.py --bundle "$1" --version "$2" --repo "$3" --url "$url"
}
ostree --repo="$work/source" init --mode=archive-z2
flatpak build-import-bundle "$work/source" "$bundle"
flatpak build-init --arch=x86_64 "$work/old" "$app" org.gnome.Platform org.gnome.Platform 51
mkdir -p "$work/old/files/bin"
printf '%s\n' '#!/bin/sh' 'echo "OverExile 0.0.0"' > "$work/old/files/bin/overexile"
chmod +x "$work/old/files/bin/overexile"
flatpak build-finish --command=overexile "$work/old"
flatpak repo --metadata="app/$app/x86_64/stable" "$work/source" > "$work/old/metadata"
# The portal rejects permission increases. Use the real package's permissions in both versions.
flatpak build-export --timestamp=2024-01-01T00:00:00Z "$work/old-repo" "$work/old" stable
flatpak build-bundle "$work/old-repo" "$work/legacy.flatpak" "$app" stable
flatpak install --user --noninteractive --no-related --no-deps --bundle "$work/legacy.flatpak"
cp "$work/legacy.flatpak" "$work/bootstrap.flatpak"
sign "$work/bootstrap.flatpak" 0.0.0 "$work/channel"
FLATPAK_USER_DIR="$work/fresh" flatpak install --user --noninteractive --no-related --no-deps --bundle "$work/bootstrap.flatpak"
fresh_origin=$(FLATPAK_USER_DIR="$work/fresh" flatpak info --user --show-origin "$app")
test "$(ostree --repo="$work/fresh/repo" remote show-url "$fresh_origin")" = "$url"
flatpak remote-add --user overexile "$work/channel/overexile.flatpakrepo"
flatpak install --user --noninteractive --no-related --no-deps --reinstall overexile "$app"
origin=$(flatpak info --user --show-origin "$app")
installed_url=$(ostree --repo="$FLATPAK_USER_DIR/repo" remote show-url "$origin")
printf 'Installed remote %s at %s\n' "$origin" "$installed_url"
test "${installed_url%/}" = "$url"
test "$(ostree --repo="$FLATPAK_USER_DIR/repo" config get "remote \"$origin\".gpg-verify")" = true
before=$(flatpak info --user --show-commit "$app")
cp "$bundle" "$work/update.flatpak"
sign "$work/update.flatpak" "$version" "$work/new"
mv "$work/channel" "$work/old-channel"
mv "$work/new" "$work/channel"
# Put the test executable inside an explicitly shared directory of this test instance.
# A fresh deployment must still run /app/bin/overexile from the actual bundle.
cp "$probe" "$work/probe"
dbus-run-session -- bash -eu -c '
    probe=(flatpak run --user --no-documents-portal --filesystem="$2/probe:ro"
        --env=OE_TEST_FLATPAK_VERSION="$3" --command="$2/probe" "$1"
        --ignored --exact desktop::update_manager::flatpak::tests::installed_update)
    flatpak permission-set flatpak updates "$1" no
    if "${probe[@]}" > "$2/declined.log" 2>&1; then
        echo "A denied portal update unexpectedly succeeded" >&2
        exit 1
    fi
    test "$(flatpak info --user --show-commit "$1")" = "$4"
    flatpak permission-set flatpak updates "$1" yes
    "${probe[@]}"
    test "$(flatpak run --user --no-documents-portal "$1" --version)" = "OverExile $3"
' _ "$app" "$work" "$version" "$before"
after=$(flatpak info --user --show-commit "$app")
test "$before" != "$after"
test "$after" = "$(cat "$work/channel/refs/heads/app/$app/x86_64/stable")"
echo "Verified legacy migration, signed portal update, and launch of OverExile $version."
