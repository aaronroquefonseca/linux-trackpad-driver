{
  description = "Linux Trackpad Driver and Trackpad Studio";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { self, nixpkgs }:
    let
      forLinux = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
    in
    {
      nixosModules.default = import ./packaging/nix/module.nix self;

      checks = forLinux (system: {
        studio = self.packages.${system}.linux-trackpad-driver-app;
        service = import ./packaging/nix/test.nix {
          pkgs = nixpkgs.legacyPackages.${system};
          module = self.nixosModules.default;
        };
      });

      packages = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          driver = pkgs.callPackage ./packaging/nix/driver.nix { rev = self.rev or "unknown"; };
        in
        {
          default = driver;
          linux-trackpad-driver = driver;
          linux-trackpad-driver-app = pkgs.callPackage ./packaging/nix/studio.nix { };
        }
      );
    };
}
