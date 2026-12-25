# Trackpad Studio

A desktop app (GTK 4, libadwaita) for the driver's settings.

It shows your real trackpads, follows your finger's pressure while you try a
setting, and saves to your own config file.

## Install it

On Arch Linux, from version 0.1.7: `yay -S linux-trackpad-driver-app`. On other systems, build it
as below. The driver works without the app.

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

The app is its own Cargo workspace, so the driver and its packages build
without GTK.

## How a change is saved

1. The driver tries it at once. If it does not accept it, the app says why and
   goes back.
2. After a short pause, the app writes it to
   `~/.config/linux-trackpad-driver/config.toml`. Your comments stay. The app
   never writes the system file.
3. Settings that leave no way to left click are only tried. They go back by
   themselves after ten seconds unless you keep them.

If something else changes the file, the app loads it again instead of writing
over it. If the file has a mistake, the app says where, and can start a new one
and keep the old one beside it.

The app shows a Magic Trackpad in the color it reports, if the driver and the app
know it. So far that is only black. A color you pick yourself wins, and is kept in
`app.toml`, next to the config file.

The app talks to the driver as described in [docs/CONTROL.md](../docs/CONTROL.md). It gets how
hard you press, not where your fingers are.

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
| `src/draw/` | The pictures. |
| `src/ui/` | The window and its pages. `link.rs` connects it to the driver. |
| `data/` | The icon and the menu entry. |

After changing the driver's settings, update the copy from the repository root:
`LTD_UPDATE_SCHEMA=1 cargo test the_app_has_a_current_copy`

## Still open

- Packages for Debian, Ubuntu and Fedora. Without a package there is no menu entry.
- One trackpad used by USB and by Bluetooth can show up as two, each with its
  own settings.
- Two built-in touchpads share one pressure setting although their units differ.
  The driver uses only one built-in touchpad at a time.
- Translations.
