{
  description = "flatkvm: per-app Flatpak KVM machines via libvirt + a pm machine-plugin";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        pm-plugin = pkgs.callPackage ./nix/pm-plugin.nix { };
        default = self.packages.${pkgs.system}.pm-plugin;
      });
    };
}
