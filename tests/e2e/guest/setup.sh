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
install -m644 /tmp/guest/60-flatkvm-agent.rules /etc/udev/rules.d/
install -m755 /tmp/guest/losos-guest-run /usr/local/bin/losos-guest-run
# /run is a fresh tmpfs at every boot, so the link LosOS's path needs and the
# account's runtime directory are made by systemd at boot, not here.
cat >/etc/tmpfiles.d/flatkvm.conf <<'TMPFILES'
d /run/current-system/sw/bin 0755 root root -
L+ /run/current-system/sw/bin/losos-guest-run - - - - /usr/local/bin/losos-guest-run
d /run/user/1000 0700 flatkvm flatkvm -
TMPFILES
# Nobody sits at this machine to answer its questions.
systemctl mask systemd-firstboot.service
systemctl enable flatkvm-x11.service qemu-guest-agent.service
systemctl enable systemd-networkd.service || true

apt-get clean
