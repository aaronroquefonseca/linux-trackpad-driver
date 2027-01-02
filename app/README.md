# Trackpad Studio

A desktop app (GTK 4, libadwaita) for the driver's settings.

It shows your real trackpads, follows your finger's pressure while you try a
setting, and saves to your own config file once you like it.

## Install it

The driver works without the app, and the app needs the driver. From version
0.1.7:

| System | Package |
| --- | --- |
| Arch | `yay -S linux-trackpad-driver-app-bin`, `linux-trackpad-driver-app` to compile it, or `linux-trackpad-driver-app-git` for the latest `main` |
| Ubuntu 24.04, Debian 13 or newer | `linux-trackpad-driver-app_*_amd64.deb` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest) |
| Fedora | `linux-trackpad-driver-app-*.x86_64.rpm` from the [latest release](https://github.com/aaronroquefonseca/linux-trackpad-driver/releases/latest) |
| NixOS | [Import the module](../INSTALL.md#nixos) and set `services.linux-trackpad-driver = { enable = true; enableStudio = true; };` |

On Arch, the first two work with any of the three driver packages and keep the one
you have. Without one, `-app-bin` also installs `linux-trackpad-driver-bin`, and
`-app` compiles `linux-trackpad-driver`. To pick another, name it in the same
command: `yay -S linux-trackpad-driver-git linux-trackpad-driver-app-bin`.

`-app-git` only works with `linux-trackpad-driver-git`, and replaces another driver
package with it. To update, name both, so that they stay in step:
`yay -S linux-trackpad-driver-git linux-trackpad-driver-app-git`.

If you installed `linux-trackpad-driver` before 0.1.7-3, or `-git` before
2026-12-27, run `yay -S` with its name once before `-app-bin`. Otherwise pacman
offers to replace it with `linux-trackpad-driver-bin`.

Install the `.deb` or `.rpm` like the driver's, with `sudo apt install ./FILE` or
`sudo dnf install ./FILE`.

## Run it from source

Needs GTK 4.14, libadwaita 1.5 and Rust 1.92 or newer.

| System | Packages |
| --- | --- |
| Arch | `gtk4 libadwaita` |
| Debian, Ubuntu | `libgtk-4-dev libadwaita-1-dev` |
| Fedora | `gtk4-devel libadwaita-devel` |

```sh
cd app
cargo run            # needs driver 0.1.6 or newer, running
cargo run -- --demo  # example trackpads, changes nothing
```

To add it to your menu, run `cargo build --release` and `sudo ./install.sh`.

The app is its own Cargo workspace, so the driver and its packages build
without GTK.

## Interaction test

**Tests** under **About and Feedback** in the main menu has the **Interaction Test**. It asks for clicks, force clicks and drags with
one to three fingers, and records how hard each finger presses meanwhile. The
recording is a JSON file that you save yourself. Nothing is sent, and it has no
keys, finger positions, names or serial numbers. It needs a driver whose `watch`
can send [every report](../docs/CONTROL.md#watch).

During the test, one, two and three fingers click left, right and middle, and
force clicks only buzz. Actions with four and five fingers, slides and gestures are
off. Your own settings come back when you close it. The test starts once the driver uses
its settings, which it only changes while no finger is on the trackpad.

## Press test

**Tests** also has the **Press Test**. It records about 160 quick clicks, double clicks and
force clicks, for tuning the experimental
[direct force click](../docs/CONFIG.md). First everything is as always, then the
direct force click is on, with some practice, and at last a click takes another
pressure. After each round it asks how that felt. The recording is a file as in the
interaction test, without where the pointer was. It needs a Magic Trackpad and a
driver that has `force.direct_rise`. Your own settings come back at the end.

## Choose how a force click starts

On **Actions**, choose the finger count and open its **Force click** action.
**Replace the click** releases the click before starting the force action, and
does not press it again when the force click ends.
**Add to the click** keeps the click held. **Use default** follows **Default
force click behavior** under **For every action**. The override follows the
force action's finger count, including when you choose to use the action of
the number Linux sees.

## How a change is saved

1. The driver tries it at once. If it does not accept it, the app says why and
   goes back to the settings before it.
2. **Looks Good** writes your changes to
   `~/.config/linux-trackpad-driver/config.toml`. Your comments stay. The app
   never writes the system file.
3. Until then, nothing is saved. When you close the window, the app asks what to do
   with your changes. If it crashes or the computer turns off, the driver goes back
   to your saved settings by itself.
4. Settings that leave no way to left click go back by themselves after ten seconds
   unless you keep them.

If something else changes the file, the app loads it again instead of writing
over it. Changes you had not saved come back with Undo. If the file has a mistake,
the app says where, and can start a new one and keep the old one beside it.

The app shows a Magic Trackpad in the color it reports, if the driver and the app
know it. So far that is only black. A color you pick yourself wins, and is kept in
`app.toml`, next to the config file.

The app talks to the driver as described in [docs/CONTROL.md](../docs/CONTROL.md). It gets how
hard you press, not where your fingers are.

**About and Feedback** in the main menu shows the versions of the app and the driver. It opens
the project, its website, discussions or a new issue in your browser, and the tests.

## Languages

The app is in English, Spanish, Brazilian Portuguese, and Simplified and
Traditional Chinese. It uses the first of your system's languages that it has, or
English. To pick another one, open **Language** in the menu at the top right. The choice is kept
in `app.toml`.

What the driver itself says, such as why it refuses a setting, is in English.
After a change in the menu, the few texts of GTK follow when the app starts again.

To correct a text, edit its file in `lang/`: the English text is on the left, the
translation on the right. Keep `{names}` in braces. To add a language, copy one of
the files, translate it and add it to `LANGUAGES` in `src/lang.rs`, then add the
menu entry and the text for software centers in `data/`. A code with a region,
like `pt_BR`, also needs a line in `detect`, which looks for the language alone.
`cargo test lang` tells what is missing.

## Several trackpads

The strip at the top picks the trackpad you see. The switch beside it says what
a change is for:

- **All trackpads** changes the shared value. If the trackpad you see had its own
  value for that setting, it goes back to the shared one. Another trackpad with
  its own value keeps it, and the app says so and offers to change it too.
- **Only this one** gives that trackpad its own value. The setting then shows
  "Only here", and the Trackpad page lists all of them.

Each page names the trackpads it reaches, and leaves out settings the chosen
trackpad does not support.

## How it is built

| File | Holds |
| --- | --- |
| `src/driver.rs` | What the driver sends. |
| `src/session.rs` | Trying and saving a change. |
| `src/file.rs` | Reading and writing the config file. |
| `src/settings.rs` | Shared and own values, undo, and the comparison with before. |
| `src/press.rs` | What a press does at each pressure. |
| `src/state.rs` | Everything the window shows. |
| `src/demo.rs`, `src/schema.json` | The example trackpads, and a copy of the driver's settings for them. |
| `src/lang.rs`, `lang/` | The languages, and the texts of each. |
| `src/draw/` | The pictures. |
| `src/ui/` | The window and its pages. `link.rs` connects it to the driver. |
| `data/` | The icon, the menu entry and the text for software centers. |
| `install.sh` | Puts the built app in place, for the packages and by hand. The packages are in `../packaging/app/` and `../packaging/arch/`. |

After changing the driver's settings, update the copy from the repository root:
`LTD_UPDATE_SCHEMA=1 cargo test the_app_has_a_current_copy`

## Still open

- One trackpad used by USB and by Bluetooth can show up as two, each with its
  own settings.
- Built-in and external touchpads share one pressure setting although their units differ.
  The driver uses only one generic touchpad at a time.
