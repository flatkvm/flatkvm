# End-to-end tests

These boot a real guest. They need root, KVM (or not: see below), `/dev/vhost-vsock`, libvirtd
(with QEMU allowed to read the test's files, as `e2e.yml` sets up), `ovmf`,
`debootstrap`, Flatpak and Xvfb. `.github/workflows/e2e.yml` is the recipe.

```sh
cargo build
tests/e2e/build-agent.sh /tmp/agent                      # flatkvm-agent, the guest's side
sudo tests/e2e/make-template.sh /tmp/template.qcow2 /tmp/agent/flatkvm-agent
sudo tests/e2e/build-test-app.sh                         # org.flatkvm.E2e, system-wide
sudo FLATKVM=$PWD/target/debug/flatkvm tests/e2e/run-debian.sh /tmp/template.qcow2
sudo FLATKVM=$PWD/target/debug/flatkvm tests/e2e/run-losos.sh /tmp/template.qcow2
```

`make-template.sh` also leaves `template.vmlinuz` and `template.initrd` beside the
image. flatkvm boots a template that has them directly and passes the app and uid on
the kernel command line (libvirt takes a command line only with a kernel); a template
without them is booted from its own UEFI loader, with no command line.

Both runs assert that the app wrote its mark from inside the guest (hostname
`flatkvm-guest`, not the host's), that flatkvm exited, and that libvirt has no
machine of flatkvm's left. `run-losos.sh` stands a machine in for LosOS's
Flatpak machine, booting the kernel and initramfs that `make-template.sh` leaves
beside the image (`template.vmlinuz`, `template.initrd`); the LosOS image itself
is not part of this repository.

Without `/dev/kvm`, flatkvm runs machines under QEMU's emulation (TCG), and
`run-losos.sh` defines its stand-in machine that way too, and leaves out the
vsock device when `/dev/vhost-vsock` cannot be opened. The Debian template
needs a kernel with 9p and virtio modules (`linux-image-amd64`, not the cloud
kernel). `run-debian.sh` still needs vsock.
