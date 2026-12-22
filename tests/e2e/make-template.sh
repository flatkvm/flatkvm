#!/usr/bin/env bash
# Builds the guest the tests run apps in: Debian booted from its kernel, an X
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

# One ext4 filesystem on the whole disk, which is what `root=/dev/vda` in
# flatkvm's kernel command line names. The kernel is booted from outside it.
truncate -s 5G "$raw"
dev=$(losetup --find --show "$raw")
mkfs.ext4 -q -L flatkvm-root "$dev"
mkdir -p "$mnt"
mount "$dev" "$mnt"

# Not older than the runner that builds flatkvm-agent: a program linked
# against a newer glibc than the guest's does not start there.
suite=trixie
packages=systemd-sysv,udev,dbus,dbus-x11,sudo,kmod,linux-image-amd64,initramfs-tools
packages+=,xvfb,x11-xkb-utils,x11-xserver-utils,flatpak,qemu-guest-agent
packages+=,libxcb-render0,libxcb-shape0,libxcb-xfixes0,e2fsprogs,xdg-user-dirs
debootstrap --variant=minbase --include="$packages" "$suite" "$mnt" http://deb.debian.org/debian

install -m755 "$agent" "$mnt/usr/local/bin/flatkvm-agent"
cp --recursive "$here/guest" "$mnt/tmp/guest"
for fs in dev proc sys; do
    mount --rbind "/$fs" "$mnt/$fs"
    mount --make-rslave "$mnt/$fs"
done
chroot "$mnt" /bin/bash /tmp/guest/setup.sh
rm --recursive "$mnt/tmp/guest"
# The kernel and initramfs go beside the image, for machines that boot them
# directly: no boot loader is involved.
cp "$mnt"/boot/vmlinuz-* "${out%.qcow2}.vmlinuz"
cp "$mnt"/boot/initrd.img-* "${out%.qcow2}.initrd"
chmod 644 "${out%.qcow2}.vmlinuz" "${out%.qcow2}.initrd"

# Everything goes to the disk before it is copied. Without this the last
# files written, the ones guest/setup.sh makes, were missing from the image.
sync --file-system "$mnt"
cleanup
sync "$raw"
debugfs -R "cat /etc/tmpfiles.d/flatkvm.conf" "$raw" 2>/dev/null | grep -q losos-guest-run ||
    { echo "guest/setup.sh's files did not reach the disk" >&2; exit 1; }
qemu-img convert -O qcow2 "$raw" "$out"
# Nothing is mounted under $work any more, so this cannot reach the host.
! findmnt --noheadings --submounts "$mnt" >/dev/null 2>&1 || { echo "still mounted: $mnt" >&2; exit 1; }
rm --recursive --force "$work"
echo "template: $out"
