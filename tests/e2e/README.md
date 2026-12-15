# End-to-end tests

These boot a real guest. They need root, KVM, `/dev/vhost-vsock`, libvirtd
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

Both runs assert that the app wrote its mark from inside the guest (hostname
`flatkvm-guest`, not the host's), that flatkvm exited, and that libvirt has no
machine of flatkvm's left. `run-losos.sh` stands a machine in for LosOS's
Flatpak machine; the LosOS image itself is not part of this repository.
