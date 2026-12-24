# Trackpad settings app

A desktop app (GTK 4, libadwaita) for the driver's settings.

**This is a preview.** The driver has no way to talk to an app yet, so the app
runs on example trackpads. It does not read or change your trackpad, your config
file or the running driver, and it forgets everything when you close it.

## Run it

Needs GTK 4.14, libadwaita 1.5 and Rust 1.92 or newer.

| System | Packages |
| --- | --- |
| Arch | `gtk4 libadwaita` |
| Debian, Ubuntu | `libgtk-4-dev libadwaita-1-dev` |
| Fedora | `gtk4-devel libadwaita-devel` |

```sh
cd app
cargo run
```

The app is its own Cargo workspace, so the driver and its packages build
without GTK.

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
| `src/demo.rs` | The example trackpads and the settings. The real driver replaces this. |
| `src/settings.rs` | Shared and own values, undo, and the comparison with before. |
| `src/press.rs` | What a press does at each pressure. |
| `src/state.rs` | Everything the window shows. |
| `src/draw/` | The pictures. |
| `src/ui/` | The window and its pages. |

## Still open

- The connection to the driver. The driver gets a socket that lists trackpads and
  settings in [#128](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/128);
  live pressure comes later. The app will save to your own config file itself.
- Saving a trackpad's own values. The driver gets a place for them in
  [#126](https://github.com/aaronroquefonseca/linux-trackpad-driver/pull/126).
- Color: trackpads do not report theirs in any way we found, so you pick it.
- Two built-in touchpads share one pressure setting although their units differ.
  The driver uses only one built-in touchpad at a time.
- Packaging, a launcher entry and translations.
