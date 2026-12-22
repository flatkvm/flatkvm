#!/usr/bin/env bash
# flatkvm's original mode: `flatkvm run APP` boots a machine from the Debian
# template, mounts the host's Flatpak in it, runs the app and, when the app
# ends, shuts the machine down. Run as root on a host with KVM and libvirtd.
#
#   run-debian.sh TEMPLATE.qcow2
set -euo pipefail
. "$(dirname "$0")/lib.sh"

template=$(realpath "$1")
home=$(mktemp -d)
export HOME=$home
# sudo on GitHub's runners keeps the runner's own XDG_* variables, which would
# send flatkvm to that account's folders instead of the ones made here.
export XDG_CONFIG_HOME=$home/.config
unset XDG_RUNTIME_DIR XDG_DATA_HOME
mkdir -p "$home/Public" "$home/.local/share/flatpak" "$home/.config"
# The app runs as an ordinary user in the guest and writes here.
chmod 1777 "$home/Public"
echo "XDG_PUBLICSHARE_DIR=$home/Public" >"$home/.config/user-dirs.dirs"

step "install the template"
install -d /usr/share/flatkvm
install -m644 "$template" /usr/share/flatkvm/template-debian.qcow2
# flatkvm boots the kernel and initramfs beside the template, so the app and
# uid can reach the guest on the kernel command line.
install -m644 "${template%.qcow2}.vmlinuz" /usr/share/flatkvm/template-debian.vmlinuz
install -m644 "${template%.qcow2}.initrd" /usr/share/flatkvm/template-debian.initrd
done_step

step "run $APP"
# The host side wants an X server (the clipboard) and a session bus
# (notifications) even when a run uses neither.
xvfb-run --auto-servernum dbus-run-session -- \
    env RUST_LOG=debug "$FLATKVM" run -k us --clipboard off --no-audio --no-network \
    --no-dbus-notifications --public-share "$APP" >"$home/flatkvm.log" 2>&1 &
pid=$!
# A failed run must not leave its machine behind for run-losos.sh to find.
trap 'virsh --connect qemu:///system destroy "$DOMAIN" >/dev/null 2>&1 || true' EXIT
wait_for 120 "the machine $DOMAIN to exist" domain_running "$DOMAIN"
echo "$DOMAIN is running"
# What the guest's agent and the app say, for dump to show.
mkdir -p /var/lib/flatkvm-e2e
cat "$(virsh --connect qemu:///system ttyconsole "$DOMAIN")" >/var/lib/flatkvm-e2e/serial.log &
domains
done_step

step "wait for the app to end and the machine to go"
wait_for 600 "flatkvm to exit" bash -c "! kill -0 $pid 2>/dev/null"
wait "$pid" || { cat "$home/flatkvm.log"; fail "flatkvm exited with an error"; }
cat "$home/flatkvm.log"
done_step

step "check what happened"
[ -f "$home/Public/ran.txt" ] || fail "the app left no mark: it did not run"
cat "$home/Public/ran.txt"
grep -q 'host=flatkvm-guest' "$home/Public/ran.txt" || fail "the app did not run in the guest"
if grep -q "host=$(hostname)" "$home/Public/ran.txt"; then fail "the app ran on the host"; fi
if domains | grep -q "^flatkvm-"; then fail "a machine is left: $(domains | tr '\n' ' ')"; fi
[ ! -e "$home/.var/run/flatkvm/$APP" ] || fail "the machine's working directory is left"
done_step
echo "debian mode: ok"
