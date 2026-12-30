# Commands and troubleshooting

## Commands

```sh
sudo ltd run                                   # daemon: setup + click engine (reads installed config when present)
sudo ltd run -c /etc/linux-trackpad-driver/config.toml
sudo ltd reconnect /dev/hidrawN                # udev entry / manual re-init (daemon running)
sudo ltd reconnect /dev/hidrawN -f -p 90      # explicit forcing while the daemon is stopped
sudo ltd reconnect /dev/hidrawN -d             # explicit manual disengage (host-click off)
sudo ltd resume -f                             # explicit resume forcing while stopped
ltd doctor                                     # read-only checklist (validates the on-disk file)
ltd --version                                  # embedded build identity (alias: -V)
```

Every command shares one config selection: `-c <file>` first, then
nonempty `LTD_CONFIG`, then `/etc/linux-trackpad-driver/config.toml`,
then built-in defaults. `run`, `reconnect`, and `resume` log the selected
source at startup (`config source: <path>; on disk` or
`<built-in defaults>; <LTD_CONFIG|installed> config missing: <path>`);
`doctor` prints the same source for the on-disk file it validated. Without
`-c` or `LTD_CONFIG`, `run` also layers the active user's file on top. A manual
`sudo ltd run` therefore uses the installed file, matching what `ltd doctor`
checked — pass `-c` only to try a different file. `sudo` strips
`LTD_CONFIG` by default, so manual runs rely on `-c` or the installed path.

`ltd --version` needs no root privileges or configuration and does not access hardware
or Git at runtime. It works outside the source checkout. For example:

```text
ltd 0.1.0 (stable, commit b32946218ca3)
ltd 0.1.0 (development, commit 18d666641963)
```

Local Cargo builds and AUR `-git` use `development`; release packages use
`stable`. Local changes add `, dirty` before the closing parenthesis. When
source metadata is unavailable, the commit is `unknown`. `ltd doctor` starts
with the same identity, and daemon startup logs it too. See
[build metadata](RELEASING.md#embedded-build-identity) for archive builds.

## Troubleshooting

Run `ltd doctor` as your ordinary user; no sudo is needed. It reads device
metadata, validates config, and checks `/proc/net/unix` for an exact-path
listening stream socket without connecting or requiring socket write access.
`LTD_SOCKET` selects a custom socket path. Socket output is an observation in
the caller's network namespace, not proof of daemon identity or responsiveness.
No observed listener does not establish that the service is stopped (for
example, it may be in another namespace). Unavailable or malformed metadata
and unsupported paths, such as relative socket paths, report **unknown**.
Kernel pathnames can also outlive an unlink or refer to another mount
namespace; this diagnostic does not authenticate the process or resolve such
pathname aliases.

Config selection is shared by every command: `-c <file>` first, then
nonempty `LTD_CONFIG`, then `/etc/linux-trackpad-driver/config.toml`, then
built-in defaults. If the environment-selected or installed file is missing,
the command reports built-in defaults and the missing path; a missing
explicit file or an invalid/unreadable selected file is an error. Doctor also
checks your own `~/.config/linux-trackpad-driver/config.toml` and says whether
it is in use. It checks files **on disk**: the daemon's log shows what it
applied (`config: applied ...`), which can differ if the service sets
`LTD_CONFIG`. `ltd doctor -c <file>` validates a specific file.

Exit 0 means the config is valid and a trackpad node, or the touchpad chosen in
`[touchpad]`, was seen. Socket status
is informational; check `systemctl is-active linux-trackpad-driver.service`
for service status.

| Symptom | Check | Fix |
|---|---|---|
| `doctor`: no trackpad seen | cable seated? BT paired? `ls /sys/class/hidraw`; `dmesg \| grep -i hid` | replug / finish BT pairing, re-run `ltd doctor` |
| `doctor`: config invalid | line names the key + accepted range | edit `/etc/linux-trackpad-driver/config.toml` (unknown keys are rejected — usually a typo); validate with `ltd doctor -c <file>` first |
| Edited config, nothing changed | `journalctl -u linux-trackpad-driver.service \| grep config:` | lift all fingers; fix the file if it says `not applied`; if it says user files are not used, the service sets `LTD_CONFIG` |
| Double input on Bluetooth | `sudo evtest` on the trackpad node vs `journalctl` | the enhanced proxy suppresses duplicates with a reversible evdev grab after its source and virtual pointer are ready; init, reconnect and resume never unbind the HID driver. Check for the `proxy: grabbed` log |
| Motion lost after suspend (clicks survive) | `journalctl -u linux-trackpad-driver-resume.service`; `sudo ltd resume` manually (daemon running) or `sudo ltd resume -f` while stopped | reinstall the system-sleep hook as executable (`../INSTALL.md`); the daemon tick re-inits drifted nodes within ~30 s as backup |

Full udev/systemd/permissions notes: [`INSTALL.md`](../INSTALL.md).

## When something fails

`[device]` settings work on their own; `[pointer]`, `[click]`,
`[haptics]`, `[force]`, `[slide]`, `[gesture]`, `[spoof]` and `[touchpad]` need `enhanced_clicks = true`.
USB proxy failure falls back to passthrough (grab released). Bluetooth keeps
native input available until an enhanced proxy session successfully grabs the
physical evdev node; failed attach and one-shot setup leave driver bindings
untouched. Device setup never depends on the click engine.

A pointer uinput write failure releases the physical grab, retires both
virtual nodes (including held keys and contacts), and marks the proxy session
unattached. An extras-only failure retires the extras keyboard node and
continues pointer motion and plain left clicks; shortcuts, right and middle
clicks are dropped until that node is created again. Partial writes and interrupted writes are completed before a
frame is considered delivered.
