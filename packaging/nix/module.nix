self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.linux-trackpad-driver;
  packages = self.packages.${pkgs.stdenv.hostPlatform.system};
  driver = packages.linux-trackpad-driver;
  toml = pkgs.formats.toml { };
  configFile = toml.generate "linux-trackpad-driver.toml" cfg.settings;
in
{
  options.services.linux-trackpad-driver = {
    enable = lib.mkEnableOption "Linux Trackpad Driver";
    enableStudio = lib.mkEnableOption "Trackpad Studio, the optional settings app";
    settings = lib.mkOption {
      type = toml.type;
      default = { };
      example = lib.literalExpression ''
        {
          device.polling_rate = 100;
          click.sensitivity = 48;
        }
      '';
      description = ''
        System-wide settings written to /etc/linux-trackpad-driver/config.toml.
        See docs/CONFIG.md for the TOML options. The active user's settings
        still apply on top of these defaults.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    services.linux-trackpad-driver.settings.schema_version = lib.mkDefault 1;
    environment.etc."linux-trackpad-driver/config.toml".source = configFile;
    environment.systemPackages = [
      driver
    ]
    ++ lib.optional cfg.enableStudio packages.linux-trackpad-driver-app;

    boot.kernelModules = [ "uinput" ];
    services.udev.packages = [ driver ];
    systemd.packages = [ driver ];
    systemd.services.linux-trackpad-driver = {
      wantedBy = [ "multi-user.target" ];
      # The daemon checks the screen lock with loginctl before sharing touches.
      path = [ config.systemd.package ];
      restartTriggers = [ configFile ];
    };

    # The packaged oneshot orders itself after these targets, once awake.
    systemd.services.linux-trackpad-driver-resume.wantedBy = [
      "suspend.target"
      "hibernate.target"
      "hybrid-sleep.target"
      "suspend-then-hibernate.target"
    ];
  };
}
