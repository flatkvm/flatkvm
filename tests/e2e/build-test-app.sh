#!/usr/bin/env bash
# Installs a real Flatpak app, org.flatkvm.E2e, into the system installation
# that flatkvm shares with its machines. The app is a few lines of shell on
# Flathub's freedesktop runtime: it writes where it ran, waits, and exits.
#
#   sudo build-test-app.sh
set -euo pipefail

runtime=25.08
dir=$(mktemp -d)

flatpak remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --system --noninteractive --assumeyes flathub "org.freedesktop.Platform//$runtime"

mkdir -p "$dir/app/files/bin"
cat >"$dir/app/metadata" <<META
[Application]
name=org.flatkvm.E2e
runtime=org.freedesktop.Platform/x86_64/$runtime
sdk=org.freedesktop.Sdk/x86_64/$runtime
command=e2e.sh
META
cat >"$dir/app/files/bin/e2e.sh" <<'APP'
#!/bin/sh
# Where the app may write is the folder the host shared in: ~/Public for
# the Debian template (flatkvm run --public-share), /mnt/out for LosOS.
for out in "$HOME/Public" /mnt/out; do
    [ -d "$out" ] && [ -w "$out" ] || continue
    printf 'host=%s kernel=%s display=%s\n' "$(cat /proc/sys/kernel/hostname)" \
        "$(cat /proc/sys/kernel/osrelease)" "${DISPLAY:-none}" >"$out/ran.txt"
done
echo "org.flatkvm.E2e started"
sleep 5
echo "org.flatkvm.E2e done"
APP
chmod +x "$dir/app/files/bin/e2e.sh"

flatpak build-finish "$dir/app"
flatpak build-export "$dir/repo" "$dir/app"
flatpak remote-add --system --if-not-exists --no-gpg-verify e2e "file://$dir/repo"
flatpak install --system --noninteractive --assumeyes e2e org.flatkvm.E2e
flatpak info --system org.flatkvm.E2e
