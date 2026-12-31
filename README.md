<div align="center">
  <img src="app/data/io.github.aaronroquefonseca.LinuxTrackpadDriver.svg" alt="" width="112">
  <h1>linux-trackpad-driver</h1>
  <p><a href="https://aaronroquefonseca.github.io/linux-trackpad-driver/">Website</a> · <a href="#install">Install</a> · <a href="docs/CONFIG.md">Settings</a></p>
</div>

A driver that brings force click to haptic trackpads on Linux. You choose how
hard to press, how the click feels and what it does.

It is made for the Apple Magic Trackpad first. Built-in and external touchpads can use it too,
but that is still experimental and
[what works depends on the touchpad](#which-trackpads-work).

- **Click and force click**: set the pressure for each, and give them different
  actions for one to five fingers.
- **Haptic feedback**: change how strong the click feels, make it soft or crisp,
  or turn it off.
- **More actions**: use mouse buttons, keys or shortcuts, also for touching
  without pressing and for a five-finger tap or pinch.
- **Smooth motion**: the pointer, scrolling and gestures keep up with a fast
  monitor.
- **Polling rate**: set it up to about 110 Hz for a Magic Trackpad over USB.
- **Several trackpads**: use them together, with shared or
  [separate settings](docs/CONFIG.md#settings-for-one-trackpad-trackpad).
- **No kernel module**: it runs as a system service and sets up your trackpad
  again when you reconnect it or wake your computer.

## Install

| System | Package |
| --- | --- |
| Arch Linux | `yay -S linux-trackpad-driver-bin` ([other AUR packages](#aur-packages)) |
| Debian, Ubuntu | `.deb` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest), then `sudo apt install ./linux-trackpad-driver_*_amd64.deb` |
| Fedora | `.rpm` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest), then `sudo dnf install ./linux-trackpad-driver-[0-9]*.x86_64.rpm` |
| NixOS | [Enable the NixOS module](INSTALL.md#nixos) in your flake |
| Others | [Build from source](INSTALL.md) with Rust 1.88 or newer |

Then start the driver and check that it finds your trackpad. On NixOS the
module starts it for you, so run only `ltd doctor`.

```sh
sudo systemctl enable --now linux-trackpad-driver.service
ltd doctor
```

If something does not work, see [troubleshooting](docs/TROUBLESHOOTING.md).

## Settings

Put your settings in `~/.config/linux-trackpad-driver/config.toml`. Start with
`schema_version = 1`, then add only the settings you want to change. Save the
file and lift your fingers to apply them. This example adds a force click that
moves windows:

```toml
schema_version = 1

[force]
force_offset = 130       # how much harder than a click
force_1 = "super+left"   # one finger
```

`/etc/linux-trackpad-driver/config.toml` holds the settings for every user. See
[all settings](docs/CONFIG.md) and [all key names](docs/KEYS.md).

## Trackpad Studio (optional)

Trackpad Studio is a separate app for changing the driver's settings.
**The driver works without it and does not install it.** You can change the
same settings in a text file.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/assets/shots/feel-dark.webp">
    <img src="site/assets/shots/feel-light.webp" width="80%" alt="The Feel page shows how hard you press and when a click becomes a force click">
  </picture>
</p>

| System | Package |
| --- | --- |
| Arch Linux | `yay -S linux-trackpad-driver-app-bin` |
| Debian 13, Ubuntu 24.04 or newer | `linux-trackpad-driver-app_*_amd64.deb` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest) |
| Fedora | `linux-trackpad-driver-app-*.x86_64.rpm` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest) |
| NixOS | [Import the module](INSTALL.md#nixos) and set `services.linux-trackpad-driver = { enable = true; enableStudio = true; };` |

You can use Trackpad Studio in English, Spanish, Brazilian Portuguese or Chinese.
See [more about the app](app/README.md).

## Which trackpads work

The Magic Trackpad comes first. The goal is to bring all these features to
every haptic trackpad that lets Linux play the click.

Other USB and Bluetooth touchpads have experimental support. Run `ltd doctor`
and [select a compatible pad by name](docs/CONFIG.md#other-touchpads-touchpad).
A mechanical clickpad can remap clicks without a pressure sensor.

| Trackpad | Status |
| --- | --- |
| Magic Trackpad (USB-C) | Works over USB and Bluetooth. The maintainer uses it every day. |
| Magic Trackpad 2 (Lightning) | Users report that it works over Bluetooth. The maintainer has not tested it. |
| Haptic Chromebooks | Experimental, tested only in simulation. Haptic force clicks, adjustable click pressure and strength, actions, pointer speed and smoothing. Needs Linux 6.18 or newer. |
| Apple silicon MacBooks | Experimental. Untested on hardware. Same features as haptic Chromebooks. Needs a recent Asahi kernel. |
| Touchpads with built-in haptic control | Experimental. Actions, pointer speed and smoothing. The driver can't change how the click feels. Includes some Intel MacBooks with Force Touch. |
| Touchpads with a mechanical click (clickpads) | Experimental. Actions, pointer speed and smoothing. Most other laptops, including older MacBooks. |

Laptop support is off by default. For force click,
[enable the touchpad and set the pressure thresholds](docs/CONFIG.md#other-touchpads-touchpad).
The last two groups support force click only if the touchpad reports pressure.
Neither provides haptic feedback for the force click.

Force click needs a trackpad that reports pressure. To adjust click strength,
Linux must be able to play the click. Run `ltd doctor` to see what your
trackpad supports.

## AUR packages

Install one of these. They replace each other, and your settings file in
`/etc/linux-trackpad-driver` is kept when you upgrade.

| Package | What it is |
| --- | --- |
| [`linux-trackpad-driver-bin`](https://aur.archlinux.org/packages/linux-trackpad-driver-bin) | Latest release, already built. Recommended. |
| [`linux-trackpad-driver`](https://aur.archlinux.org/packages/linux-trackpad-driver) | Latest release, built on your computer. |
| [`linux-trackpad-driver-git`](https://aur.archlinux.org/packages/linux-trackpad-driver-git) | Newest code from `main`, built on your computer. |

Trackpad Studio has the same three: `linux-trackpad-driver-app-bin`,
`linux-trackpad-driver-app` and `linux-trackpad-driver-app-git`. The last one needs
`linux-trackpad-driver-git`.

## Safety

This is an unofficial, reverse-engineered driver, not affiliated with or endorsed
by Apple.

Some hardware settings go beyond what Apple offers. They work in tests, but
their long-term effects have not been measured. Extreme values may cause extra
wear or damage. Start with the defaults and change hardware settings in small
steps.

This software is provided **as is, without warranty**. To the extent permitted by
applicable law, the authors and contributors disclaim liability for hardware
damage, data loss, or other damages arising from its use. See the licenses for
the applicable terms.

## Development

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```

See [how it works](docs/ARCHITECTURE.md), [what is known about the
hardware](docs/RESEARCH.md), [the control socket](docs/CONTROL.md) for apps, and
[releasing](docs/RELEASING.md). Read [how to contribute](CONTRIBUTING.md) before you
open a pull request.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you prefer.
