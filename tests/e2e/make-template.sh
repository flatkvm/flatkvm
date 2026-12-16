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
    # What was bound into the chroot goes first, and is slaved so that
    # unmounting it here cannot unmount it on the host.
    if findmnt --noheadings "$mnt" >/dev/null 2>&1; then
        umount --recursive "$mnt"
    fi
    [ -z "$dev" ] || losetup --detach "$dev"
    dev=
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
for fs in dev proc sys; do
    mount --rbind "/$fs" "$mnt/$fs"
    mount --make-rslave "$mnt/$fs"
done
chroot "$mnt" /bin/bash /tmp/guest/setup.sh
rm --recursive "$mnt/tmp/guest"
# The kernel and initramfs go beside the image, for a machine that boots them
# directly: there is no firmware to depend on, and GRUB, which CI's template
# could not make find its config, is not in the way.
cp "$mnt"/boot/vmlinuz-* "${out%.qcow2}.vmlinuz"
cp "$mnt"/boot/initrd.img-* "${out%.qcow2}.initrd"
chmod 644 "${out%.qcow2}.vmlinuz" "${out%.qcow2}.initrd"

cleanup
qemu-img convert -O qcow2 "$raw" "$out"
# Nothing is mounted under $work any more, so this cannot reach the host.
! findmnt --noheadings --submounts "$mnt" >/dev/null 2>&1 || { echo "still mounted: $mnt" >&2; exit 1; }
rm --recursive --force "$work"
echo "template: $out"
