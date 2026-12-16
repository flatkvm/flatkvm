#!/bin/bash
# Runs inside the template's root, as root, once debootstrap is done.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive

echo flatkvm-guest >/etc/hostname
echo 'LABEL=flatkvm-root / ext4 defaults 0 1' >/etc/fstab

# The one account apps run as: flatkvm-agent mounts shares with sudo.
useradd --create-home --uid 1000 --shell /bin/bash flatkvm
echo 'flatkvm ALL=(ALL) NOPASSWD:ALL' >/etc/sudoers.d/flatkvm
chmod 440 /etc/sudoers.d/flatkvm
passwd --lock root >/dev/null

install -m644 /tmp/guest/flatkvm-x11.service /etc/systemd/system/
install -m644 /tmp/guest/flatkvm-agent.service /etc/systemd/system/
install -m755 /tmp/guest/losos-guest-run /usr/local/bin/losos-guest-run
# /run is a fresh tmpfs at every boot, so the link LosOS's path needs is made
# by systemd at boot, not here.
cat >/etc/tmpfiles.d/flatkvm.conf <<'TMPFILES'
d /run/current-system/sw/bin 0755 root root -
L+ /run/current-system/sw/bin/losos-guest-run - - - - /usr/local/bin/losos-guest-run
TMPFILES
systemctl enable flatkvm-x11.service flatkvm-agent.service qemu-guest-agent.service
systemctl enable systemd-networkd.service || true

# The kernel is told its root by UUID, and the console goes to the serial
# port so a failed boot says why.
sed -i 's/^GRUB_TIMEOUT=.*/GRUB_TIMEOUT=0/' /etc/default/grub
sed -i 's|^GRUB_CMDLINE_LINUX=.*|GRUB_CMDLINE_LINUX="console=ttyS0 net.ifnames=0"|' /etc/default/grub
grub-install --target=x86_64-efi --efi-directory=/boot/efi --removable --no-nvram
update-grub
# A chroot on a loop device cannot always tell grub-install where the root
# is, which leaves GRUB at its prompt. This stub on the ESP finds the root by
# its label and hands over to the config update-grub wrote.
mkdir -p /boot/efi/EFI/BOOT /boot/efi/EFI/debian
cat >/boot/efi/EFI/BOOT/grub.cfg <<'STUB'
insmod part_gpt
insmod ext2
search --no-floppy --label flatkvm-root --set=root
set prefix=($root)/boot/grub
configfile $prefix/grub.cfg
STUB
cp /boot/efi/EFI/BOOT/grub.cfg /boot/efi/EFI/debian/grub.cfg
apt-get clean
