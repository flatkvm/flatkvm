#!/usr/bin/env bash
# Builds the guest the tests run apps in: Debian booting under UEFI, an X
# server, Flatpak, and flatkvm-agent started at boot. It plays the part of
# the template that upstream flatkvm ships as template-debian.qcow2.
#
#   sudo make-template.sh OUT.qcow2 FLATKVM_AGENT_BINARY
set -euo pipefail

out=$(realpath -m "$1")
agent=$(realpath "$2")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
raw=$work/disk.raw
mnt=$work/root
dev=

cleanup() {
    umount --recursive "$mnt" 2>/dev/null || true
    [ -z "$dev" ] || losetup --detach "$dev" || true
}
trap cleanup EXIT

# One ESP for GRUB's removable path, which OVMF boots without NVRAM
# entries, and one root the machine's kernel finds by UUID.
truncate -s 5G "$raw"
sgdisk --new=1:0:+256M --typecode=1:ef00 --new=2:0:0 --typecode=2:8300 "$raw" >/dev/null
dev=$(losetup --find --show --partscan "$raw")
mkfs.vfat -F32 "${dev}p1" >/dev/null
mkfs.ext4 -q -L flatkvm-root "${dev}p2"
mkdir -p "$mnt"
mount "${dev}p2" "$mnt"
mkdir -p "$mnt/boot/efi"
mount "${dev}p1" "$mnt/boot/efi"

packages=systemd-sysv,udev,dbus,dbus-x11,sudo,kmod,linux-image-amd64,initramfs-tools
packages+=,grub-efi-amd64,xvfb,x11-xkb-utils,x11-xserver-utils,flatpak,qemu-guest-agent
packages+=,libxcb-render0,libxcb-shape0,libxcb-xfixes0,e2fsprogs,xdg-user-dirs
debootstrap --variant=minbase --include="$packages" bookworm "$mnt" http://deb.debian.org/debian

install -m755 "$agent" "$mnt/usr/local/bin/flatkvm-agent"
cp --recursive "$here/guest" "$mnt/tmp/guest"
for fs in dev proc sys; do mount --rbind "/$fs" "$mnt/$fs"; done
chroot "$mnt" /bin/bash /tmp/guest/setup.sh
rm --recursive "$mnt/tmp/guest"

cleanup
dev=
qemu-img convert -O qcow2 "$raw" "$out"
rm --recursive --force "$work"
echo "template: $out"
