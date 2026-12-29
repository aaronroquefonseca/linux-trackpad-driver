{ pkgs, module }:
pkgs.testers.runNixOSTest {
  name = "linux-trackpad-driver";
  nodes.machine = {
    imports = [ module ];
    services.linux-trackpad-driver = {
      enable = true;
      settings.device.polling_rate = 90;
    };
  };

  testScript = ''
    machine.wait_for_unit("linux-trackpad-driver.service")
    machine.wait_for_file("/run/linux-trackpad-driver/control.sock")
    machine.succeed("ltd --version")
    machine.fail("command -v ltd-app")
    machine.succeed("journalctl -u linux-trackpad-driver | grep 'config: polling 90 Hz'")
    machine.succeed("test -c /dev/uinput")
    machine.succeed("test -f /etc/udev/rules.d/99-linux-trackpad-driver.rules")
    for mode in ("suspend", "hibernate", "hybrid-sleep", "suspend-then-hibernate"):
        machine.succeed(f"test -e /etc/systemd/system/{mode}.target.wants/linux-trackpad-driver-resume.service")

    # Automatic helpers must leave a stopped daemon off.
    machine.succeed("systemctl stop linux-trackpad-driver.service")
    machine.succeed("systemctl start linux-trackpad-driver-reconnect@hidraw42.service")
    machine.succeed("systemctl start linux-trackpad-driver-resume.service")
    machine.fail("systemctl is-active linux-trackpad-driver.service")
  '';
}
