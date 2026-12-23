# What the prototype runs, at the versions LosOS Desktop pins (the nixpkgs in
# its flake.lock). Only libkrun is built differently: with virtio-net, which
# passt needs.
{
  pkgs ? import (fetchTarball {
    url = "https://releases.nixos.org/nixos/unstable/nixos-26.11pre1125864.2786a2a72088/nixexprs.tar.xz";
    sha256 = "sha256-pAEASBc6wof0S58XcSEdZoQ2iFQDkCnZwH+wFLrkd1Q=";
  }) { },
}:
let
  crun =
    (pkgs.crun.override { libkrun = pkgs.libkrun.override { withNet = true; }; }).overrideAttrs
      (old: {
        # Podman has no way to hand a libkrun machine a socket; this adds one.
        patches = (old.patches or [ ]) ++ [ ./crun-vsock-port.patch ];
      });
  # crun runs containers in small libkrun machines when it is called krun.
  krun = pkgs.runCommand "krun" { } "mkdir -p $out/bin; ln -s ${crun}/bin/crun $out/bin/krun";
in
pkgs.buildEnv {
  name = "flatkvm-krun";
  ignoreCollisions = true;
  pathsToLink = [ "/bin" ];
  paths = [
    krun
    pkgs.bash
    pkgs.coreutils
    pkgs.gawk
    pkgs.flatpak
    pkgs.gnugrep
    pkgs.gnused
    pkgs.grim
    pkgs.passt
    pkgs.podman
    pkgs.procps
    pkgs.sway-unwrapped
    pkgs.util-linux
    pkgs.waypipe
  ];
  postBuild = ''
    ln -s ${pkgs.dbus}/bin/dbus-daemon ${pkgs.dbus}/bin/dbus-run-session $out/bin/
    ln -s ${pkgs.dbus}/share/dbus-1/session.conf $out/session.conf
    ln -s ${pkgs.pkgsStatic.busybox}/bin/busybox $out/busybox-static
  '';
}
