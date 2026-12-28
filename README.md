<div align="center">
  <img src="app/data/io.github.aaronroquefonseca.LinuxTrackpadDriver.svg" alt="" width="112">
  <h1>linux-trackpad-driver</h1>
  <p><a href="https://aaronroquefonseca.github.io/linux-trackpad-driver/">Website</a> · <a href="#install">Install</a> · <a href="docs/CONFIG.md">Settings</a></p>
</div>

A driver that brings force click to the Apple Magic Trackpad on Linux. You
choose how hard to press, how the click feels and what it does.

- **Click and force click**: set the pressure for each, and give them different
  actions for one to five fingers.
- **Haptic feedback**: change how strong the click feels, make it soft or crisp,
  or turn it off.
- **More actions**: use mouse buttons, keys or shortcuts, also for touching
  without pressing and for a five-finger tap or pinch.
- **Smooth motion**: the pointer, scrolling and gestures keep up with a fast
  monitor.
- **Several trackpads**: use them together, with shared or
  [separate settings](docs/CONFIG.md#settings-for-one-trackpad-trackpad).
- **No kernel module**: it runs as a normal service, and sets the trackpad up
  again after you reconnect it or wake the computer.

## Install

| System | Package |
| --- | --- |
| Arch Linux | `yay -S linux-trackpad-driver-bin` ([other AUR packages](#aur-packages)) |
| Debian, Ubuntu | `.deb` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest), then `sudo apt install ./linux-trackpad-driver_*_amd64.deb` |
| Fedora | `.rpm` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest), then `sudo dnf install ./linux-trackpad-driver-[0-9]*.x86_64.rpm` |
| Others | [Build from source](INSTALL.md) with Rust 1.88 or newer |

Then start the driver and check that it finds your trackpad:

```sh
sudo systemctl enable --now linux-trackpad-driver.service
ltd doctor
```

If something does not work, see [troubleshooting](docs/TROUBLESHOOTING.md).

## Settings

Put your settings in `~/.config/linux-trackpad-driver/config.toml`. You only need
the lines you want to change, and they apply when you save the file and lift your
fingers. This one adds a force click that moves windows:

```toml
schema_version = 1

[force]
force_offset = 130       # how much harder than a click
force_1 = "super+left"   # one finger
```

`/etc/linux-trackpad-driver/config.toml` holds the settings for every user. See
[all settings](docs/CONFIG.md) and [all key names](docs/KEYS.md).

## Trackpad Studio (optional)

Prefer a window to a text file? Trackpad Studio is a separate app for the same
settings. **The driver does not need it and does not install it.** Everything
works without it.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/assets/shots/feel-dark.webp">
    <img src="site/assets/shots/feel-light.webp" width="80%" alt="Trackpad Studio showing a press going through the click and force click levels">
  </picture>
</p>

| System | Package |
| --- | --- |
| Arch Linux | `yay -S linux-trackpad-driver-app-bin` |
| Debian 13, Ubuntu 24.04 or newer | `linux-trackpad-driver-app_*_amd64.deb` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest) |
| Fedora | `linux-trackpad-driver-app-*.x86_64.rpm` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest) |

It speaks English, Spanish, Brazilian Portuguese and Chinese. See
[more about the app](app/README.md).

## Which trackpads work

The Magic Trackpad comes first. The goal is the same control on every haptic
trackpad that lets Linux play its click.

| Trackpad | Status |
| --- | --- |
| Magic Trackpad (USB-C) | Works over USB and Bluetooth. The maintainer uses it every day. |
| Magic Trackpad 2 (Lightning) | Not tested by the maintainer, but reported working by users over Bluetooth so far. |
| Haptic laptop touchpads that let Linux play the click | Experimental and [off by default](docs/CONFIG.md#other-touchpads-touchpad). Force click and click strength are built in, but only tried on a simulated touchpad. Needs Linux 6.18 or the Asahi kernel. |
| Other laptop touchpads | Experimental and off by default. Actions, pointer speed and smoothing. Tested on one Dell laptop. |

Force click needs a trackpad that measures pressure, and haptic settings need one
that lets the driver play the click. `ltd doctor` tells what yours can do.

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

It can set hardware values that Apple's own settings do not offer. They work in
tests, but nobody has measured what extreme values do over a long time, so damage
or extra wear cannot be ruled out. Start from the defaults and change hardware
settings in small steps.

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
