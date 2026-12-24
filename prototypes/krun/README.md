# Prototype: Flatpak apps in libkrun machines, without libvirt

An experiment beside flatkvm. Nothing in flatkvm uses it.

Flatpak writes a launcher for every app it installs, and `FLATPAK_BINARY` names
the program it puts in them. Here that is `flatpak-run`, which opens the app in
a small virtual machine of its own: rootless Podman, crun and libkrun, with no
libvirt, no QEMU and no daemon. In the machine `guest` starts the app under
Flatpak, so the app's own sandbox still applies.

| File | What it is |
| --- | --- |
| `default.nix` | the programs, at the versions LosOS Desktop pins |
| `crun-apps.patch` | lets Podman hand a libkrun machine one socket, for windows, and opens no ports to it |
| `flatpak-run` | what every launcher runs |
| `guest` | the first program in the machine |
| `make-probe`, `test` | tiny apps that report where they run, and the test that opens them |
| `test-window` | opens an app from Flathub and takes a picture of its window |

```sh
nix-build prototypes/krun -o /tmp/krun
export FLATKVM_KRUN=/tmp/krun
prototypes/krun/test /tmp/out
prototypes/krun/test-window /tmp/out
```

It needs `/dev/kvm`: libkrun has no software emulation to fall back on.
