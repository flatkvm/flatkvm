<p align="center">
  <img src="https://github.com/flatkvm/flatkvm/blob/master/flatkvm.png?raw=true" height="150" width="150" alt="Flatkvm logo"/>
</p>

Flatkvm is a tool to easily run [flatpak](https://flatpak.org/) apps isolated inside a VM, using QEMU/KVM.

**WARNING**: This is beta quality software and hasn't been externally audited, use it with care. If you need trusted isolation, take a look at [Qubes OS](https://www.qubes-os.org/).

# How does it work?

The **flatkvm** binary on the Host executes a QEMU instance accelerated by KVM, using an snapshot of a specialized template as root filesystem, and a per-app virtual disk image which is automatically created on demand. The VM starts an Xorg session running [i3wm](https://i3wm.org/) and [flatkvm-agent](https://github.com/flatkvm/flatkvm-agent), a small program which communicates with the binary on the Host using a **virtio-vsock** device.

Once the session in the VM is ready, **flatkvm** instructs the **agent** to mount the flatpak directories, shared read-only from the Host using **virtio-9p**, and to execute the flatpak application indicated in by the user in the command line.

Afterward, **flatkvm** and **agent** keep the communication open to notify about clipboard events, D-Bus notifications, and to signal the eventual termination of the flatpak application. Once the app has exited, **flatkvm** sends an ACPI shutdown signal to the VM using the **QMP** interface.

# Demo

[![Video](https://img.youtube.com/vi/K_FizklyrKs/maxresdefault.jpg)](https://youtu.be/K_FizklyrKs)



# What changed in this fork (LosOS)

**Rust 2024.** Every crate is `edition = "2024"`; built on rustc ≥ 1.85
(1.99 tested). Official `cargo update` + `cargo fix --edition`; git deps
pinned to explicit revs; committed `Cargo.lock`. No downgrades. `cargo fmt`
clean. See `docs/pm-plugin.md`.

**Without KVM.** When `/dev/kvm` is missing (a container, a nested virtual
machine) both modes run the machine under QEMU's software emulation: libvirt
type `qemu`, CPU `maximum`, and a boot given eight times as long to answer.
`FLATKVM_ACCEL=tcg` or `kvm` decides instead of the check for `/dev/kvm`.

**Host refactor.** `flatkvm run` no longer spawns `qemu-system-x86_64` and no
longer opens a QMP socket. It creates a **per-app auto-managed machine** on
libvirt (`qemu:///system`, pm-compatible domain shape) named
`flatkvm-<app-id>`, spoken to in libvirt's own protocol through
`derisk-libvirt`, the client derisk's Machines use, so there is no `virsh` and
no `libvirt.so` here. The machine is never defined: libvirt forgets it when it
stops and destroys it if flatkvm dies, then talks to the guest over the **vsock guest-agent
channel** libvirt provides (`org.qemu.guest_agent.0`) plus flatkvm's existing
agent channel (`org.flatkvm.port.0`, virtio-serial relayed to a host Unix
socket). App-id validation, virtio-9p shares (`/var/lib/flatpak` ro,
`~/.local/share/flatpak` ro, optional public/download), clipboard/D-Bus relay
and the agent protocol are preserved. Create/start/shutdown/teardown are
invisible; **no shared or default app VM; no user-managed VMs**; nothing
unprivileged-user-session QEMU. No `QemuRunner::run()`, no QMP, no dead
QEMU-spawning code. (See `docs/pm-plugin.md` for a reconciliation note on
user-session QEMU vs LosOS system libvirt + vsock.)

**pm `machine-plugin`.** `pm-plugin/` is a separate cargo workspace producing
`libvirt.wasm`, a drop-in **replacement** for pm's `libvirt` component. No WIT
changes; `launchers = ["virsh"]`; only generated domain XML is extended
(flatkvm 9p + `org.flatkvm.port.0` + `org.qemu.guest_agent.0` + vsock/waypipe
for `flatkvm-*`; pm base vsock/guest-agent kept; `pm:plugin/host.log` only;
no WASI). `pm-plugin/build.sh`; `encoder/`. Sign/install into
`$XDG_CONFIG_HOME/pm/plugins/libvirt.wasm` (`pm sign`, `pm trust`,
`--allow-unsigned-plugins` for dev). **Replace** pm's libvirt; pm asks only
the first machine-plugin. See `pm-plugin/README.md`.

**waypipe-over-vsock.** Reused from LosOS Desktop (not wayland-satellite):
no emulated screen, virtio-vsock port 7350, guest `waypipe --vsock -s 2:7350
server`, LosOS `waypipe client`. pm base already does this for LosOS
machines; flatkvm keeps it.

**Nix.** Flatkvm itself shipped no Nix before; added `flake.nix` +
`nix/pm-plugin.nix` exposing `packages.<system>.pm-plugin` installing
`share/pm/plugins/libvirt.wasm`. Consumer seam = LosOS
`nixos/pkgs/pm-plugins.nix`; existing shared `flatpak` machine untouched;
**not** editing the Desktop repo; **not** building Nix here. Rollback in
`pm-plugin/README.md`.

**Status.** Beta; not externally audited; lightweight checks only; what is
unverified: `docs/pm-plugin.md`.

**License.** GPL-3.0. Original Copyright (C) 2019 Sergio Lopez
<slp@sinrega.org>; retains `LICENSE`. `pm-plugin/` includes GPL-3.0-only
code copied/adapted from pm (`plugins/libvirt`, `wit/plugin.wit`, `encoder`).

# Known issues
 
 - **If enabled, all clipboard contents of the Host are shared with the VM**: Automatic clipboard sharing implies that all contents of the Host are sent to the VM, and viceversa, which is a significant breach in the isolation. Ideally, clipboard sharing should be on-demand, probably provided by some D-Bus service, and integrated in the UI.
   - On version **0.1.5**, flatpak implements the *discrete* clipboard mode, which can be selected by passing the *--clipboard discrete* argument on the command line. In this mode, the flatkvm no longer sends all Host's clipboard updates to the VM. Instead, clipboard data must explicitly shared using [flatkvm-paste](https://github.com/flatkvm/flatkvm-paste).
 
 - **Two-finger/wheel scrolling doesn't work**: QEMU's GTK UI seems to have trouble receiving scrolling events on Wayland. The workaround is switching to **GNOME on Xorg**. This is being tracked in [#3](https://github.com/flatkvm/flatkvm/issues/3).
 
 - **Spotify starts up but the VM is immediately shut down**: Spotify (and probably some other apps too) fork+exec's after running, which confuses the **flatkvm-agent** into thinking the app has already exited. The workaround is passing the **-n** flag to **flatkvm run** to disable automatic shut down.
 
  - **The first run of Steam takes a long time**: This is the result of combination of **virtio-9p**'s poor performance and Steam insisting of inspecting each library present in the package. After Steam has updated itself, its runtime (and the games) will reside in the dedicated virtual disk, so this will no longer be an issue.
  
  - **VirtualBox can't start any VM when there's a Flatkvm application running**: Flatkvm uses KVM, which implies loading and initializing **kvm.ko**. As multiple virtualization technologies can't be simultaneously enabled on the same machine, VirtualBox can't be used in parallel with Flatkvm. The only possible workaround is switching from VirtualBox to **virt-manager**.
  
  - **KeepassXC can't save nor open any database**: KeepassXC, and possibly other apps, doesn't play nice with xdg-desktop-portal file access model. This is being tracked in [#2](https://github.com/flatkvm/flatkvm/issues/2).

 
# Line limit

No source file may pass 200 lines. `bun tools/check-lines/check-lines.ts` fails a
new file over the limit, and `src/main.rs`, which is listed in
`tools/check-lines/line-limit.json`, if it grows. After splitting it by purpose,
run it with `--update` to write the shorter length down.

# Tests and CI

`cargo test` runs the unit tests and the property tests (`tests/properties.rs`
and `src/losos/recipe/properties.rs`), which use [tear](https://github.com/anomalyco/tear):
they generate many inputs, shrink a failure to the smallest one and print a
`PBT_REPLAY=...` command that replays it. tear turns on serde's `derive`
feature, which `qapi-spec` cannot build with, so `vendor/qapi-spec` is a copy
with that one fix, used through `[patch]`. CI (`.github/workflows/`) also checks
formatting, clippy, the line limit and the pm plugin, and `e2e.yml` boots a
real guest under KVM: it builds a Debian template (`tests/e2e/make-template.sh`),
installs a Flatpak app, runs it with `flatkvm run` and with `flatkvm run
--losos`, and asserts that the app ran in the guest and that no machine is left.
`tests/e2e/README.md` says how to run it by hand.

# Installing
## Fedora
 
The easiest way to give flatkvm a try is by using [this Copr repository](https://copr.fedorainfracloud.org/coprs/slp/flatkvm/):
 
```
$ sudo dnf copr enable slp/flatkvm

$ sudo dnf install flatkvm
```

The install some app using flatpak:

```
flatpak install --user --from https://firefox-flatpak.mojefedora.cz/org.mozilla.FirefoxNightly.flatpakref
```

And execute it with flatkvm:

```
flatkvm run org.mozilla.FirefoxNightly
```
## Other distros

Despite its young age, flatkvm is already quite complex with four different components ([flatkvm](https://github.com/flatkvm/flatkvm), [flatkvm-agent](https://github.com/flatkvm/flatkvm-agent), [flatkvm-linux](https://github.com/flatkvm/flatkvm-linux) and [flatkvm-template-debian](https://github.com/flatkvm/flatkvm-template-debian)) interacting between them. Being honest, porting, packaging and testing it for every distro requires an amount of time I don't currently have, so I'm focusing on Fedora.

Or course, if you want to volunteer to port and maintain flatkvm for another distro, you'll be more than welcome! ;-)

## LosOS mode: `flatkvm run --losos <app>`

Beside the Debian template's mode, which is unchanged. The app is installed in
LosOS's Flatpak machine, and `--losos` runs it in a copy of that machine instead
of the host or the Debian template:

- libvirt's description of the Flatpak machine (the one made from the
  `losos-flatpak` template, which has to be off) is copied and changed only
  where it must differ: a new name and no UUID, a disposable disk on top of the
  machine's, a private disk for the app, and a vsock address libvirt picks. It
  boots the way pm made the template boot.
- The copy is started with `virDomainCreateXML` and the autodestroy flag, so it
  is never defined, and libvirt pulls its plug if flatkvm dies.
- The guest runs `losos-guest-run --wait --private <disk> <app>`: the private
  disk becomes the app's folder under `~/.var/app`, the app starts in the user's
  manager and the command returns when the app ends. flatkvm then shuts the
  machine down. The private disk, `/var/lib/flatkvm/<uid>/<app>.private.qcow2`,
  is all that outlives a run.
- The windows reach the desktop as any machine's do, through the guest's
  waypipe and derisk's vsock gate. There is no clipboard bridge or D-Bus
  relay in this mode yet.

The folder `/var/lib/flatkvm` has to exist as a sticky, world-writable folder
(like `/tmp`) so QEMU, which runs as another user, can read the disks; each
person gets a folder in it that only they can write. A NixOS module makes it.
