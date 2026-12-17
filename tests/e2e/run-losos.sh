#!/usr/bin/env bash
# `flatkvm run --losos APP`: the app in a machine copied from the Flatpak
# machine pm made, which flatkvm finds in libvirt by its template mark. The
# real one is LosOS's; this run stands one in, made from the Debian template
# with a launcher like LosOS's, so what is tested is flatkvm's side: finding
# the machine, copying it, starting it unattended, running the app through
# the guest agent and tearing the copy down. Run as root with KVM and libvirtd.
#
#   run-losos.sh TEMPLATE.qcow2
set -euo pipefail
. "$(dirname "$0")/lib.sh"

template=$(realpath "$1")
state=/var/lib/flatkvm-e2e
out=$state/out
mkdir -p "$out"
# The app runs as an ordinary user in the guest and writes here.
chmod 1777 "$out"
install -m644 "$template" "$state/losos-flatpak.qcow2"
install -m644 "${template%.qcow2}.vmlinuz" "$state/losos-flatpak.vmlinuz"
install -m644 "${template%.qcow2}.initrd" "$state/losos-flatpak.initrd"
rm -f "$out/ran.txt" "$state/serial.log"

# Without KVM the machine is emulated, as flatkvm's copy of it is; without a
# vhost-vsock device it has no vsock (only windows reaching a desktop use it).
if [ -e /dev/kvm ]; then
    type=kvm cpu="<cpu mode='host-passthrough'/>"
else
    type=qemu cpu="<cpu mode='maximum'/>"
fi
vsock="<vsock model='virtio'><cid auto='yes'/></vsock>"
{ : </dev/vhost-vsock; } 2>/dev/null || vsock=

step "define the Flatpak machine"
virsh --connect qemu:///system define /dev/stdin <<XML
<domain type='$type'>
  <name>losos-flatpak</name>
  <metadata>
    <pm:machine xmlns:pm='https://losos-project.github.io/xmlns/pm-machine/1'>
      <pm:template name='losos-flatpak' digest='e2e'/>
    </pm:machine>
  </metadata>
  <memory unit='MiB'>1536</memory>
  <vcpu>2</vcpu>
  <os>
    <type arch='x86_64' machine='q35'>hvm</type>
    <kernel>$state/losos-flatpak.vmlinuz</kernel>
    <initrd>$state/losos-flatpak.initrd</initrd>
    <cmdline>root=LABEL=flatkvm-root rw console=ttyS0 net.ifnames=0</cmdline>
  </os>
  <features><acpi/><apic/></features>
  $cpu
  <on_poweroff>destroy</on_poweroff>
  <on_reboot>destroy</on_reboot>
  <on_crash>destroy</on_crash>
  <devices>
    <disk type='file' device='disk'>
      <driver name='qemu' type='qcow2'/>
      <source file='$state/losos-flatpak.qcow2'/>
      <target dev='vda' bus='virtio'/>
    </disk>
    <filesystem type='mount' accessmode='passthrough'>
      <source dir='/var/lib/flatpak'/><target dir='flatpak'/><readonly/>
    </filesystem>
    <filesystem type='mount' accessmode='passthrough'>
      <source dir='$out'/><target dir='out'/>
    </filesystem>
    <channel type='unix'><target type='virtio' name='org.qemu.guest_agent.0'/></channel>
    $vsock
    <video><model type='none'/></video>
    <serial type='file'><source path='$state/serial.log'/><target port='0'/></serial>
    <console type='pty'/>
    <memballoon model='virtio'/>
  </devices>
</domain>
XML
done_step

step "run $APP with --losos"
"$FLATKVM" run --losos "$APP" || fail "flatkvm run --losos exited with $?"
done_step

step "check what happened"
[ -f "$out/ran.txt" ] || fail "the app left no mark: it did not run"
cat "$out/ran.txt"
grep -q 'host=flatkvm-guest' "$out/ran.txt" || fail "the app did not run in the guest"
if grep -q "host=$(hostname)" "$out/ran.txt"; then fail "the app ran on the host"; fi
left=$(domains | grep -v '^losos-flatpak$' || true)
[ -z "$left" ] || fail "a machine is left: $left"
if ls /var/lib/flatkvm/0/*.root.qcow2 >/dev/null 2>&1; then fail "the copy's disk is left"; fi
ls -l /var/lib/flatkvm/0/
done_step
echo "--losos mode: ok"
